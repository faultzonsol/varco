//! `varco-video` at work: started, and its pictures as they come.

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, OnceLock};

/// Pictures the app may hold at a time (`varco-video`'s `HELD`).
const HELD: usize = 16;
/// DRM's names for the pictures' formats: eight bits, and ten.
pub(crate) const NV12: u32 = u32::from_le_bytes(*b"NV12");
pub(crate) const P010: u32 = u32::from_le_bytes(*b"P010");
/// The widest and the tallest picture taken.
const WIDEST: u32 = 8192;

/// What `varco-video` sends of a picture (`struct picture`).
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Message {
    pub at: f64,
    pub width: u32,
    pub height: u32,
    pub x: u32,
    pub y: u32,
    pub coded_width: u32,
    pub coded_height: u32,
    pub format: u32,
    pub planes: u32,
    pub matrix: u32,
    pub full_range: u32,
    pub modifier: u64,
    pub file: [u32; 4],
    pub offset: [u32; 4],
    pub pitch: [u32; 4],
    pub files: u32,
    pub place: u32,
}

impl Message {
    /// Whether a plane is all within a memory of `bytes`. A row of either plane is as many samples as the
    /// picture is wide: the colours are half as many, in pairs.
    fn fits(&self, plane: usize, bytes: u64) -> bool {
        let (columns, rows) = (self.coded_width.next_multiple_of(2), self.coded_height.div_ceil(1 + plane as u32));
        let row = u64::from(columns) * if self.format == P010 { 2 } else { 1 };
        let (offset, pitch) = (u64::from(self.offset[plane]), u64::from(self.pitch[plane]));
        rows > 0 && pitch >= row && offset + pitch * u64::from(rows - 1) + row <= bytes
    }
}

/// How large the memory behind a file is; 0 when it does not say.
fn bytes(file: &OwnedFd) -> u64 {
    // SAFETY: only asks, of a file of ours.
    unsafe { libc::lseek(file.as_raw_fd(), 0, libc::SEEK_END) }.try_into().unwrap_or(0)
}

/// A picture on the graphics card. Dropped, its memory is the decoder's again, which until then
/// keeps it as it is.
pub struct Frame {
    pub(crate) message: Message,
    pub(crate) files: Vec<OwnedFd>,
    back: Arc<OwnedFd>,
    pixels: OnceLock<Option<Arc<Vec<u8>>>>,
}

impl Frame {
    /// When it is shown, in seconds.
    pub fn at(&self) -> f64 {
        self.message.at
    }

    pub fn size(&self) -> (u32, u32) {
        (self.message.width, self.message.height)
    }

    /// Its pixels, brought back from the card: slow, for who cannot do without.
    pub fn bgra(&self) -> Option<Arc<Vec<u8>>> {
        self.pixels.get_or_init(|| crate::reader::read(self).map(Arc::new)).clone()
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        let place = self.message.place as u8;
        // SAFETY: a byte of ours, to a socket of ours.
        unsafe { libc::send(self.back.as_raw_fd(), (&raw const place).cast(), 1, libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT) };
    }
}

pub enum Input<'a> {
    /// A file, or an address.
    File(&'a str),
    /// What is written to [`Decoder::child`]'s input, in this format.
    Pipe(&'a str),
}

pub struct Decoder {
    pub child: Child,
    pictures: Pictures,
}

/// `varco-video`, with of the app's environment only what a driver is chosen and found by.
pub(crate) fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    let wanted = |name: &str| name.starts_with("LIBVA_") || name == "LD_LIBRARY_PATH" || name == "HOME";
    command.env_clear().envs(std::env::vars_os().filter(|(name, _)| name.to_str().is_some_and(wanted)));
    // Mesa keeps no compiled shaders for a decoder: no files to write, no threads for them.
    command.env("MESA_SHADER_CACHE_DISABLE", "true").stdin(Stdio::null()).stderr(Stdio::null());
    command
}

/// The pictures of a [`Decoder`].
pub struct Pictures(Arc<OwnedFd>);

impl Decoder {
    /// `program`: `varco-video`; `node`: the card's (`/dev/dri/renderD128`). The first picture
    /// is the one up at `from`.
    pub fn start(program: &Path, node: &Path, from: f64, input: Input) -> io::Result<Self> {
        let mut ends = [0; 2];
        // SAFETY: room for the two it gives.
        if unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0, ends.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // Whoever waits for a picture looks around now and then.
        let often = libc::timeval { tv_sec: 0, tv_usec: 100_000 };
        // SAFETY: a value of the size given; without it `next` only waits longer.
        unsafe {
            libc::setsockopt(ends[0], libc::SOL_SOCKET, libc::SO_RCVTIMEO, (&raw const often).cast(), size_of::<libc::timeval>() as u32);
        }
        // SAFETY: both are new, and nobody else's.
        let (ours, theirs) = unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };
        let (format, source, stdin) = match input {
            Input::File(source) => ("-", source, Stdio::null()),
            Input::Pipe(format) => (format, "pipe:0", Stdio::piped()),
        };
        let child = command(program)
            .arg(node)
            .arg(format!("{from:.6}"))
            .args([format, source])
            .stdin(stdin)
            .stdout(Stdio::from(theirs))
            .stderr(Stdio::piped())
            .spawn()?;
        Ok(Self { child, pictures: Pictures(Arc::new(ours)) })
    }

    pub fn split(self) -> (Child, Pictures) {
        (self.child, self.pictures)
    }
}

impl Pictures {
    /// Whether the decoder waits for the app to be done with a picture, and not the other way
    /// round.
    pub fn all_out(&self) -> bool {
        // Each that is out holds the socket.
        Arc::strong_count(&self.0) > HELD
    }

    /// The next one; `None` when the video is over. An error of kind `WouldBlock` when none came
    /// for a tenth of a second, and of `UnexpectedEof` when the program went before the end: what
    /// it wrote says why.
    pub fn next(&self) -> io::Result<Option<Frame>> {
        const FILES: usize = 4;
        // SAFETY: plain numbers.
        let mut message: Message = unsafe { std::mem::zeroed() };
        let mut part = libc::iovec { iov_base: (&raw mut message).cast(), iov_len: size_of::<Message>() };
        // Aligned for the header that is written there.
        let mut control = [0u64; 16];
        // SAFETY: zeros are an empty one.
        let mut head: libc::msghdr = unsafe { std::mem::zeroed() };
        head.msg_iov = &raw mut part;
        head.msg_iovlen = 1;
        head.msg_control = control.as_mut_ptr().cast();
        // SAFETY: only counts.
        head.msg_controllen = unsafe { libc::CMSG_SPACE((FILES * size_of::<i32>()) as u32) } as _;
        let got = loop {
            // SAFETY: `head` points at what is above, which outlives the call.
            let got = unsafe { libc::recvmsg(self.0.as_raw_fd(), &raw mut head, libc::MSG_CMSG_CLOEXEC) };
            if got >= 0 {
                break got as usize;
            }
            let why = io::Error::last_os_error();
            // It went without reading all we sent it: said once, and what it had sent is still here.
            if !matches!(why.kind(), io::ErrorKind::Interrupted | io::ErrorKind::ConnectionReset) {
                return Err(why);
            }
        };
        let mut files = Vec::new();
        // SAFETY: the kernel wrote the headers, and the files it names are ours from here on.
        unsafe {
            let mut each = libc::CMSG_FIRSTHDR(&raw const head);
            while !each.is_null() {
                if (*each).cmsg_level == libc::SOL_SOCKET && (*each).cmsg_type == libc::SCM_RIGHTS {
                    let count = ((*each).cmsg_len as usize - libc::CMSG_LEN(0) as usize) / size_of::<i32>();
                    let first = libc::CMSG_DATA(each).cast::<i32>();
                    files.extend((0..count).map(|n| OwnedFd::from_raw_fd(first.add(n).read_unaligned())));
                }
                each = libc::CMSG_NXTHDR(&raw const head, each);
            }
        }
        match got {
            0 => return Err(io::ErrorKind::UnexpectedEof.into()),
            1 => return Ok(None),
            _ => {}
        }
        let planes = message.planes as usize;
        if got != size_of::<Message>()
            || planes != 2
            || !message.at.is_finite()
            || files.len() != message.files as usize
            || message.file[..planes].iter().any(|file| *file >= message.files)
            // It decodes what any site sends: what it says is not taken on trust.
            || !(1..=WIDEST).contains(&message.width)
            || !(1..=WIDEST).contains(&message.height)
            || message.coded_width > 2 * WIDEST
            || message.coded_height > 2 * WIDEST
            || message.x > message.coded_width
            || message.y > message.coded_height
            || (0..planes).any(|plane| !message.fits(plane, bytes(&files[message.file[plane] as usize])))
        {
            return Err(io::Error::other("not a picture"));
        }
        Ok(Some(Frame { message, files, back: self.0.clone(), pixels: OnceLock::new() }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PICTURE: Message = Message {
        at: 1.0, width: 64, height: 48, x: 0, y: 0, coded_width: 64, coded_height: 48, format: NV12, planes: 2,
        matrix: 1, full_range: 0, modifier: 0, file: [0; 4], offset: [0, 64 * 48, 0, 0], pitch: [64, 64, 0, 0], files: 1, place: 3,
    };

    /// What the app makes of a picture that comes with a memory of `bytes`.
    fn taken(message: Message, bytes: i64) -> bool {
        let mut ends = [0; 2];
        // SAFETY: what is made here is owned here, and every pointer is to something above it.
        unsafe {
            assert_eq!(libc::socketpair(libc::AF_UNIX, libc::SOCK_SEQPACKET, 0, ends.as_mut_ptr()), 0);
            let (ours, theirs) = (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1]));
            let file = OwnedFd::from_raw_fd(libc::memfd_create(c"picture".as_ptr(), 0));
            assert_eq!(libc::ftruncate(file.as_raw_fd(), bytes), 0);
            let mut part = libc::iovec { iov_base: (&raw const message).cast_mut().cast(), iov_len: size_of::<Message>() };
            let mut control = [0u64; 4];
            let mut head: libc::msghdr = std::mem::zeroed();
            (head.msg_iov, head.msg_iovlen, head.msg_control) = (&raw mut part, 1, control.as_mut_ptr().cast());
            head.msg_controllen = libc::CMSG_SPACE(4) as _;
            let first = libc::CMSG_FIRSTHDR(&raw const head);
            ((*first).cmsg_level, (*first).cmsg_type) = (libc::SOL_SOCKET, libc::SCM_RIGHTS);
            (*first).cmsg_len = libc::CMSG_LEN(4) as _;
            libc::CMSG_DATA(first).cast::<i32>().write_unaligned(file.as_raw_fd());
            assert!(libc::sendmsg(theirs.as_raw_fd(), &raw const head, 0) > 0);
            matches!(Pictures(Arc::new(ours)).next(), Ok(Some(_)))
        }
    }

    #[test]
    fn a_picture_is_all_in_its_memory() {
        let all = 64 * 48 * 3 / 2;
        assert!(taken(PICTURE, all));
        assert!(!taken(PICTURE, all - 1), "the colours go on after the end");
        assert!(!taken(Message { offset: [0, u32::MAX, 0, 0], ..PICTURE }, all), "they begin after it");
        assert!(!taken(Message { pitch: [u32::MAX, 64, 0, 0], ..PICTURE }, all), "rows that long are not there");
        assert!(!taken(Message { pitch: [64, 32, 0, 0], ..PICTURE }, all), "a row does not hold its pixels");
        assert!(!taken(Message { format: P010, ..PICTURE }, all), "ten bits take twice as much");
        assert!(taken(Message { format: P010, pitch: [128; 4], offset: [0, 128 * 48, 0, 0], ..PICTURE }, 2 * all));
    }
}
