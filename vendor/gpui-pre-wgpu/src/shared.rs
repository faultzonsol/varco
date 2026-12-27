//! local patch: pictures that another part of the app draws, with OpenGL and on the
//! same card, and that the window shows from where they are: an image of gpui ([`gpui::ImageId`])
//! whose texture is not the atlas's own.

use std::collections::HashMap;
use std::os::fd::{FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Context as _, Result, ensure};
use ash::vk;
use gpui::ImageId;
use wgpu::hal::{self, api::Vulkan};

use crate::WgpuContext;

/// What it takes to draw into one: OpenGL's `GL_EXT_memory_object_fd` takes the file.
pub struct SharedImage {
    pub file: OwnedFd,
    pub bytes: u64,
    /// Vulkan's names for the card and its driver: they must be OpenGL's too.
    pub device: [u8; 16],
    pub driver: [u8; 16],
}

#[derive(Default)]
struct Shared {
    card: Option<(Arc<wgpu::Device>, Arc<wgpu::Queue>)>,
    images: HashMap<usize, wgpu::Texture>,
}

static SHARED: Mutex<Option<Shared>> = Mutex::new(None);
/// Counts the times something stopped being shared: the atlases look whether it was theirs.
static GONE: AtomicU64 = AtomicU64::new(0);

fn shared() -> MutexGuard<'static, Option<Shared>> {
    SHARED.lock().unwrap_or_else(|e| e.into_inner())
}

/// The windows draw with this card from now on: what was shared on another is gone.
pub(crate) fn set_card(context: &WgpuContext) {
    let card = Some((context.device.clone(), context.queue.clone()));
    *shared() = Some(Shared { card, images: HashMap::new() });
}

/// The texture of an image that is shared.
pub(crate) fn texture(id: ImageId) -> Option<wgpu::Texture> {
    shared().as_ref()?.images.get(&id.0).cloned()
}

/// Whether the image still has its texture: not after the card was lost.
pub fn is_shared(id: ImageId) -> bool {
    shared().as_ref().is_some_and(|shared| shared.images.contains_key(&id.0))
}

/// The image goes once no window draws it.
pub fn unshare(id: ImageId) {
    if let Some(shared) = shared().as_mut() {
        shared.images.remove(&id.0);
    }
    GONE.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn gone() -> u64 {
    GONE.load(Ordering::Relaxed)
}

/// A texture for an image, RGBA, its first row at the top, that OpenGL may draw into. Only with
/// Vulkan, and a driver that gives its memory to others.
pub fn share(id: ImageId, width: u32, height: u32) -> Result<SharedImage> {
    let (device, queue) = shared().as_ref().and_then(|shared| shared.card.clone()).context("no window yet")?;
    ensure!(width > 0 && height > 0 && width.max(height) <= device.limits().max_texture_dimension_2d, "{width}x{height}");
    let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
    // SAFETY: the device lives as long as `device`, and what is made of it goes to a texture of it.
    let (texture, image) = unsafe {
        let hal_device = device.as_hal::<Vulkan>().context("the window is not drawn with Vulkan")?;
        ensure!(
            hal_device.enabled_device_extensions().contains(&ash::khr::external_memory_fd::NAME),
            "the driver does not share its memory"
        );
        let (image, memory, shared) = memory(&hal_device, size)?;
        let texture = hal_device.texture_from_raw(
            image,
            &hal::TextureDescriptor {
                label: Some("shared"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUses::RESOURCE | wgpu::TextureUses::COPY_DST,
                memory_flags: hal::MemoryFlags::empty(),
                view_formats: Vec::new(),
            },
            None,
            hal::vulkan::TextureMemory::Dedicated(memory),
        );
        (texture, shared)
    };
    // SAFETY: made just now by this device, as described.
    let texture = unsafe {
        device.create_texture_from_hal::<Vulkan>(
            texture,
            &wgpu::TextureDescriptor {
                label: Some("shared"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
        )
    };
    // As it is drawn from, for good: a later change of layout could lose what OpenGL drew.
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("shared") });
    encoder.transition_resources(
        std::iter::empty(),
        std::iter::once(wgpu::TextureTransition { texture: &texture, selector: None, state: wgpu::TextureUses::RESOURCE }),
    );
    queue.submit([encoder.finish()]);
    if let Some(shared) = self::shared().as_mut() {
        shared.images.insert(id.0, texture);
    }
    Ok(image)
}

/// OpenGL has drawn into the image and is done, and the window is about to show it. Vulkan does
/// not promise that it sees what others wrote into its memory, unless it is told.
pub fn drawn(id: ImageId) {
    let (card, texture) = match shared().as_ref() {
        Some(shared) => (shared.card.clone(), shared.images.get(&id.0).cloned()),
        None => return,
    };
    let (Some((device, queue)), Some(texture)) = (card, texture) else { return };
    // Two sets of commands, since one takes only wgpu's or only Vulkan's own. This one changes
    // nothing: with it the texture stays for as long as the card is at the other.
    let mut stays = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("shared") });
    stays.transition_resources(
        std::iter::empty(),
        std::iter::once(wgpu::TextureTransition { texture: &texture, selector: None, state: wgpu::TextureUses::RESOURCE }),
    );
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("shared") });
    // SAFETY: a barrier, on an image that is alive, in the layout it has since it was made.
    unsafe {
        let (Some(hal_device), Some(image)) = (device.as_hal::<Vulkan>(), texture.as_hal::<Vulkan>()) else { return };
        let barrier = vk::ImageMemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
            .dst_access_mask(vk::AccessFlags::SHADER_READ)
            .old_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
            .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(image.raw_handle())
            .subresource_range(vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            });
        encoder.as_hal_mut::<Vulkan, _, _>(|encoder| {
            if let Some(encoder) = encoder {
                hal_device.raw_device().cmd_pipeline_barrier(
                    encoder.raw_handle(),
                    vk::PipelineStageFlags::ALL_COMMANDS,
                    vk::PipelineStageFlags::FRAGMENT_SHADER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &[barrier],
                );
            }
        });
    }
    queue.submit([encoder.finish(), stays.finish()]);
}

/// An image with memory of its own, and the file that names it.
unsafe fn memory(
    device: &hal::vulkan::Device,
    size: wgpu::Extent3d,
) -> Result<(vk::Image, vk::DeviceMemory, SharedImage)> {
    const KIND: vk::ExternalMemoryHandleTypeFlags = vk::ExternalMemoryHandleTypeFlags::OPAQUE_FD;
    let raw = device.raw_device();
    let (instance, card) = (device.shared_instance().raw_instance(), device.raw_physical_device());
    // SAFETY: plain Vulkan on a device that is alive; what fails half way is freed.
    unsafe {
        let mut names = vk::PhysicalDeviceIDProperties::default();
        instance.get_physical_device_properties2(card, &mut vk::PhysicalDeviceProperties2::default().push_next(&mut names));
        let (device_name, driver_name) = (names.device_uuid, names.driver_uuid);
        let mut external = vk::ExternalMemoryImageCreateInfo::default().handle_types(KIND);
        let image = raw.create_image(
            &vk::ImageCreateInfo::default()
                .push_next(&mut external)
                .image_type(vk::ImageType::TYPE_2D)
                .format(vk::Format::R8G8B8A8_UNORM)
                .extent(vk::Extent3D { width: size.width, height: size.height, depth: 1 })
                .mip_levels(1)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .tiling(vk::ImageTiling::OPTIMAL)
                .usage(vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::COLOR_ATTACHMENT)
                .sharing_mode(vk::SharingMode::EXCLUSIVE)
                .initial_layout(vk::ImageLayout::UNDEFINED),
            None,
        )?;
        let need = raw.get_image_memory_requirements(image);
        let kinds = instance.get_physical_device_memory_properties(card);
        let kind = kinds.memory_types_as_slice().iter().enumerate().position(|(n, kind)| {
            need.memory_type_bits & (1 << n) != 0 && kind.property_flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)
        });
        let mut own = vk::MemoryDedicatedAllocateInfo::default().image(image);
        let mut export = vk::ExportMemoryAllocateInfo::default().handle_types(KIND);
        let allocated = kind.context("no memory for it").and_then(|kind| {
            let info = vk::MemoryAllocateInfo::default()
                .allocation_size(need.size)
                .memory_type_index(kind as u32)
                .push_next(&mut own)
                .push_next(&mut export);
            Ok(raw.allocate_memory(&info, None)?)
        });
        let memory = match allocated {
            Ok(memory) => memory,
            Err(why) => {
                raw.destroy_image(image, None);
                return Err(why);
            }
        };
        let file = raw.bind_image_memory(image, memory, 0).and_then(|()| {
            let info = vk::MemoryGetFdInfoKHR::default().memory(memory).handle_type(KIND);
            ash::khr::external_memory_fd::Device::new(instance, raw).get_memory_fd(&info)
        });
        match file {
            Ok(file) => {
                let file = OwnedFd::from_raw_fd(file);
                let shared = SharedImage { file, bytes: need.size, device: device_name, driver: driver_name };
                Ok((image, memory, shared))
            }
            Err(why) => {
                raw.destroy_image(image, None);
                raw.free_memory(memory, None);
                Err(why.into())
            }
        }
    }
}
