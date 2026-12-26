/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: the DynamicsCompressorNode, which Servo has no engine for.
//! <https://webaudio.github.io/web-audio-api/#DynamicsCompressorNode-processing>

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use malloc_size_of_derive::MallocSizeOf;

use crate::audio_node::{AudioNodeEngine, AudioNodeType, BlockInfo, ChannelInfo};
use crate::block::{Chunk, FRAMES_PER_BLOCK_USIZE, Tick};
use crate::param::{Param, ParamType};

/// The look-ahead: the signal comes out this late (seconds), so that its gain is
/// already down when a peak arrives.
const LOOK_AHEAD: f32 = 0.006;

#[derive(Clone, Debug, MallocSizeOf)]
pub struct DynamicsCompressorNodeOptions {
    pub threshold: f32,
    pub knee: f32,
    pub ratio: f32,
    pub attack: f32,
    pub release: f32,
    /// Where the node leaves its gain reduction, in decibels, after each block: the
    /// bits of an `f32`.
    #[ignore_malloc_size_of = "Shared with the DOM node"]
    pub reduction: Arc<AtomicU32>,
}

#[derive(AudioNodeCommon)]
pub(crate) struct DynamicsCompressorNode {
    channel_info: ChannelInfo,
    threshold: Param,
    knee: Param,
    ratio: Param,
    attack: Param,
    release: Param,
    reduction: Arc<AtomicU32>,
    compressor_gain: f32,
    /// The delayed signal: a ring of the look-ahead's length for each channel.
    delay: Vec<Vec<f32>>,
    position: usize,
    /// Frames in a row whose input had fewer channels than `delay`.
    narrow_frames: usize,
}

/// The compression curve, sampled for a block.
#[derive(Clone, Copy, Debug)]
struct Curve {
    /// Decibels.
    threshold: f32,
    /// Decibels above the threshold.
    knee: f32,
    ratio: f32,
    linear_threshold: f32,
}

impl Curve {
    fn new(threshold: f32, knee: f32, ratio: f32) -> Self {
        Self {
            threshold,
            knee,
            ratio,
            linear_threshold: to_linear(threshold),
        }
    }

    /// <https://webaudio.github.io/web-audio-api/#compression-curve>
    ///
    /// The identity up to the threshold, 1/ratio decibels per decibel from the knee's end,
    /// and between them a parabola (in decibels) that leaves and joins them with their slope.
    fn apply(&self, value: f32) -> f32 {
        if value <= self.linear_threshold {
            return value;
        }
        let over = to_decibels(value) - self.threshold;
        let bend = 1. / self.ratio - 1.;
        to_linear(if over < self.knee {
            self.threshold + over + bend * over * over / (2. * self.knee)
        } else {
            self.threshold + over + bend * (over - self.knee / 2.)
        })
    }

    /// <https://webaudio.github.io/web-audio-api/#computing-the-makeup-gain>
    fn makeup_gain(&self) -> f32 {
        (1. / self.apply(1.)).powf(0.6)
    }
}

/// <https://webaudio.github.io/web-audio-api/#linear-to-decibel>
fn to_decibels(gain: f32) -> f32 {
    if gain == 0. { -1000. } else { 20. * gain.log10() }
}

/// <https://webaudio.github.io/web-audio-api/#decibels-to-linear-gain-unit>
fn to_linear(decibels: f32) -> f32 {
    10_f32.powf(decibels / 20.)
}

/// <https://webaudio.github.io/web-audio-api/#computing-the-envelope-rate>, attacking:
/// within a quarter of a decibel of the detector after `attack` frames. In \[0, 1\], and
/// larger the farther the gain is.
fn attack_rate(compressor_gain: f32, detector_average: f32, attack: f32) -> f32 {
    let distance = to_decibels(compressor_gain / detector_average).max(0.5);
    1. - (0.25 / distance).powf(1. / attack)
}

/// The same, releasing: 10 decibels in `release` frames. Always above 1.
fn release_rate(release: f32) -> f32 {
    to_linear(10. / release)
}

impl DynamicsCompressorNode {
    pub fn new(options: DynamicsCompressorNodeOptions, channel_info: ChannelInfo) -> Self {
        Self {
            channel_info,
            threshold: Param::new_krate(options.threshold),
            knee: Param::new_krate(options.knee),
            ratio: Param::new_krate(options.ratio),
            attack: Param::new_krate(options.attack),
            release: Param::new_krate(options.release),
            reduction: options.reduction,
            compressor_gain: 1.,
            delay: Vec::new(),
            position: 0,
            narrow_frames: 0,
        }
    }

    /// The parameters' values for this block (they are all k-rate).
    fn update_parameters(&mut self, info: &BlockInfo) {
        for param in [
            &mut self.threshold,
            &mut self.knee,
            &mut self.ratio,
            &mut self.attack,
            &mut self.release,
        ] {
            param.update(info, Tick(0));
        }
    }

    /// Make `delay` as wide as the input. It narrows only once what the wider input left
    /// in it has come out.
    fn fit_channels(&mut self, channels: usize, look_ahead: usize) {
        if channels >= self.delay.len() {
            self.narrow_frames = 0;
        } else {
            self.narrow_frames += FRAMES_PER_BLOCK_USIZE;
            if self.narrow_frames >= look_ahead + FRAMES_PER_BLOCK_USIZE {
                self.delay.truncate(channels);
                self.narrow_frames = 0;
            }
        }
        while self.delay.len() < channels {
            // Mono becomes stereo with the same sound on both sides.
            let ring = match self.delay.len() {
                1 => self.delay[0].clone(),
                _ => vec![0.; look_ahead],
            };
            self.delay.push(ring);
        }
    }
}

impl AudioNodeEngine for DynamicsCompressorNode {
    fn node_type(&self) -> AudioNodeType {
        AudioNodeType::DynamicsCompressionNode
    }

    fn process(&mut self, mut inputs: Chunk, info: &BlockInfo) -> Chunk {
        debug_assert!(inputs.len() == 1);
        self.update_parameters(info);

        let look_ahead = ((LOOK_AHEAD * info.sample_rate).round() as usize).max(1);
        let block = &mut inputs.blocks[0];
        self.fit_channels(block.chan_count().max(1) as usize, look_ahead);
        block.mix(self.delay.len() as u8, self.channel_info.interpretation);
        block.explicit_repeat();

        // Steps 1-3.
        let attack = self.attack.value() * info.sample_rate;
        let release = release_rate(self.release.value() * info.sample_rate);
        let curve = Curve::new(self.threshold.value(), self.knee.value(), self.ratio.value());
        let makeup_gain = curve.makeup_gain();

        let mut iter = block.iter();
        while let Some(mut frame) = iter.next() {
            // The channels are turned down together, by the loudest.
            let mut input = 0_f32;
            frame.mutate_with(|sample, _| input = input.max(sample.abs()));

            // Step 5.1-5.2.
            let attenuation = if input < 0.0001 || !input.is_finite() {
                1.
            } else {
                curve.apply(input) / input
            };
            let releasing = attenuation > self.compressor_gain;
            // Steps 5.3-5.5. The detector curve is 1 throughout: the detector follows the
            // signal at once, and attack and release alone smooth the gain.
            let detector_average = attenuation.min(1.);
            // Steps 5.6-5.8.
            if releasing {
                self.compressor_gain = (self.compressor_gain * release).min(1.);
            } else {
                let rate = attack_rate(self.compressor_gain, detector_average, attack);
                self.compressor_gain += (detector_average - self.compressor_gain) * rate;
            }
            // Step 5.9.
            let reduction_gain = self.compressor_gain * makeup_gain;

            let position = self.position;
            let delay = &mut self.delay;
            frame.mutate_with(|sample, channel| {
                let late = std::mem::replace(&mut delay[channel as usize][position], *sample);
                *sample = late * reduction_gain;
            });
            self.position = (position + 1) % look_ahead;
        }

        // Step 8. The makeup gain is left out: `reduction` is 0 without a signal, as its
        // definition says, and as browsers answer.
        self.reduction
            .store(to_decibels(self.compressor_gain).to_bits(), Ordering::Relaxed);
        inputs
    }

    fn get_param(&mut self, id: ParamType) -> &mut Param {
        match id {
            ParamType::Threshold => &mut self.threshold,
            ParamType::Knee => &mut self.knee,
            ParamType::Ratio => &mut self.ratio,
            ParamType::Attack => &mut self.attack,
            ParamType::Release => &mut self.release,
            _ => panic!("Unknown param {:?} for DynamicsCompressorNode", id),
        }
    }
}
