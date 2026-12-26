/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use cssparser::Parser;
use dom_struct::dom_struct;
use script_bindings::cell::DomRefCell;
use script_bindings::codegen::GenericBindings::AnimationEffectBinding::{
    AnimationEffectMethods, ComputedEffectTiming, EffectTiming, FillMode, OptionalEffectTiming,
    PlaybackDirection,
};
use script_bindings::codegen::GenericBindings::WindowBinding::WindowMethods;
use script_bindings::error::{Error, Fallible};
use script_bindings::num::Finite;
use script_bindings::reflector::Reflector;
use script_bindings::root::{Dom, DomRoot};
use script_bindings::str::DOMString;
use style::parser::Parse;
use style::stylesheets::CssRuleType;
use style::values::generics::easing::{BeforeFlag, TimingKeyword};
use style::values::specified::TimingFunction;
use style_traits::{ParsingMode, ToCss};

use crate::css::css::parser_context_for_document;
use crate::dom::animation::Animation;
use crate::dom::bindings::codegen::Bindings::AnimationBinding::AnimationMethods;
use crate::dom::bindings::root::MutNullableDom;
use crate::dom::{Document, Window};
use crate::dom::bindings::codegen::UnionTypes::UnrestrictedDoubleOrString;

/// <https://drafts.csswg.org/web-animations-1/#animationeffect>
#[dom_struct]
pub(crate) struct AnimationEffect {
    reflector: Reflector,

    /// The window that this `AnimationEffect` was constructed in.
    window: Dom<Window>,

    specified_timing_properties: DomRefCell<SpecifiedTimingProperties>,

    /// <https://drafts.csswg.org/web-animations-1/#animation-associated-effect>: the animation
    /// it is the effect of (local patch).
    animation: MutNullableDom<Animation>,
}

#[derive(Clone, JSTraceable, MallocSizeOf)]
struct SpecifiedTimingProperties {
    /// <https://drafts.csswg.org/web-animations-1/#start-delay>
    start_delay: Finite<f64>,

    /// <https://drafts.csswg.org/web-animations-1/#end-delay>
    end_delay: Finite<f64>,

    /// <https://drafts.csswg.org/web-animations-1/#fill-mode>
    fill_mode: FillMode,

    /// <https://drafts.csswg.org/web-animations-1/#iteration-count>
    iteration_count: f64,

    /// <https://drafts.csswg.org/web-animations-1/#iteration-start>
    iteration_start: Finite<f64>,

    /// <https://drafts.csswg.org/web-animations-1/#iteration-duration>
    iteration_duration: IterationDurationOrAuto,

    /// <https://drafts.csswg.org/web-animations-1/#playback-direction>
    playback_direction: PlaybackDirection,

    /// <https://drafts.csswg.org/css-easing-2/#easing-function>
    #[no_trace]
    easing_function: TimingFunction,
}

impl AnimationEffect {
    pub(crate) fn new_inherited(window: &Window) -> Self {
        Self {
            reflector: Reflector::new(),
            window: Dom::from_ref(window),

            // The default values of the timing properties specified here don't matter.
            // There is no way to construct a AnimationEffect without subsequently initializing them,
            // even if they're not passed to the constructor.
            specified_timing_properties: DomRefCell::new(SpecifiedTimingProperties {
                start_delay: Default::default(),
                end_delay: Default::default(),
                fill_mode: FillMode::None,
                iteration_count: Default::default(),
                iteration_start: Default::default(),
                iteration_duration: IterationDurationOrAuto::Auto,
                playback_direction: PlaybackDirection::Normal,
                easing_function: TimingFunction::Keyword(TimingKeyword::Linear),
            }),
            animation: Default::default(),
        }
    }

    pub(crate) fn animation(&self) -> Option<DomRoot<Animation>> {
        self.animation.get()
    }

    pub(crate) fn set_animation(&self, animation: Option<&Animation>) {
        self.animation.set(animation);
    }

    /// <https://drafts.csswg.org/web-animations-1/#active-duration>, in milliseconds.
    fn active_duration(&self) -> f64 {
        let timing = self.specified_timing_properties.borrow();
        let duration = timing.iteration_duration.computed_value();
        if duration == 0. || timing.iteration_count == 0. {
            0.
        } else {
            duration * timing.iteration_count
        }
    }

    /// <https://drafts.csswg.org/web-animations-1/#end-time>, in milliseconds.
    pub(crate) fn end_time(&self) -> f64 {
        let active_duration = self.active_duration();
        let timing = self.specified_timing_properties.borrow();
        (*timing.start_delay + active_duration + *timing.end_delay).max(0.)
    }

    /// local patch: how far into its keyframes the effect is at a local time, and in
    /// which of its iterations; `None` when it is not in effect.
    /// <https://drafts.csswg.org/web-animations-1/#core-animation-effect-calculations>
    pub(crate) fn progress_at(&self, local_time: f64, playback_rate: f64) -> Option<(f64, f64)> {
        #[derive(PartialEq)]
        enum Phase {
            Before,
            Active,
            After,
        }

        let active_duration = self.active_duration();
        let end_time = self.end_time();
        let timing = self.specified_timing_properties.borrow();
        let delay = *timing.start_delay;
        let forwards = playback_rate >= 0.;

        // <https://drafts.csswg.org/web-animations-1/#animation-effect-phases-and-states>
        let before_active = delay.min(end_time).max(0.);
        let active_after = (delay + active_duration).min(end_time).max(0.);
        let phase = if local_time < before_active || (!forwards && local_time == before_active) {
            Phase::Before
        } else if local_time > active_after || (forwards && local_time == active_after) {
            Phase::After
        } else {
            Phase::Active
        };

        // <https://drafts.csswg.org/web-animations-1/#calculating-the-active-time>
        let active_time = match (&phase, timing.fill_mode) {
            (Phase::Active, _) => local_time - delay,
            (Phase::Before, FillMode::Backwards | FillMode::Both) => (local_time - delay).max(0.),
            (Phase::After, FillMode::Forwards | FillMode::Both) => {
                (local_time - delay).clamp(0., active_duration)
            },
            _ => return None,
        };

        // <https://drafts.csswg.org/web-animations-1/#calculating-the-overall-progress>
        let duration = timing.iteration_duration.computed_value();
        let overall_progress = *timing.iteration_start +
            match phase {
                _ if duration != 0. => active_time / duration,
                Phase::Before => 0.,
                _ => timing.iteration_count,
            };

        // <https://drafts.csswg.org/web-animations-1/#calculating-the-simple-iteration-progress>
        let mut progress = if overall_progress.is_infinite() {
            *timing.iteration_start % 1.
        } else {
            overall_progress % 1.
        };
        if progress == 0. &&
            phase != Phase::Before &&
            active_time == active_duration &&
            timing.iteration_count != 0.
        {
            progress = 1.;
        }

        // <https://drafts.csswg.org/web-animations-1/#calculating-the-current-iteration>
        let iteration = if phase == Phase::After && timing.iteration_count.is_infinite() {
            f64::INFINITY
        } else if progress == 1. {
            overall_progress.floor() - 1.
        } else {
            overall_progress.floor()
        };

        // <https://drafts.csswg.org/web-animations-1/#calculating-the-directed-progress>
        let is_odd = iteration.is_finite() && iteration % 2. != 0.;
        let is_reversed = match timing.playback_direction {
            PlaybackDirection::Normal => false,
            PlaybackDirection::Reverse => true,
            PlaybackDirection::Alternate => is_odd,
            PlaybackDirection::Alternate_reverse => iteration.is_finite() && !is_odd,
        };
        if is_reversed {
            progress = 1. - progress;
        }

        // <https://drafts.csswg.org/web-animations-1/#calculating-the-transformed-progress>
        let before_flag = if (phase == Phase::Before && !is_reversed) ||
            (phase == Phase::After && is_reversed)
        {
            BeforeFlag::Set
        } else {
            BeforeFlag::Unset
        };
        let epsilon = 1. / (200. * (duration / 1000.).max(0.001));
        let transformed = timing
            .easing_function
            .to_computed_value_without_context()
            .calculate_output(progress, before_flag, epsilon);
        Some((transformed, iteration))
    }

    pub(crate) fn window(&self) -> &Window {
        &self.window
    }

    /// <https://drafts.csswg.org/web-animations-1/#update-the-timing-properties-of-an-animation-effect>
    pub(crate) fn update_the_timing_properties(
        &self,
        input: &OptionalEffectTiming,
    ) -> Fallible<()> {
        // Step 1. If the iterationStart member of input exists and is less than zero,
        // throw a TypeError and abort this procedure.
        if input
            .iterationStart
            .is_some_and(|iteration_start| *iteration_start < 0.0)
        {
            return Err(Error::Type(
                c"Negative values for iterationStart are not allowed".to_owned(),
            ));
        }

        // Step 2. If the iterations member of input exists, and is less than zero or is the value NaN,
        // throw a TypeError and abort this procedure.
        if input
            .iterations
            .is_some_and(|iterations| iterations < 0.0 || iterations.is_nan())
        {
            return Err(Error::Type(
                c"\"iterations\" must be a positive number".to_owned(),
            ));
        }

        // Step 3. If the duration member of input exists, and is less than zero, is the value NaN,
        // or is a string other than the lowercase auto, throw a TypeError and abort this procedure.
        let Ok(duration) = input
            .duration
            .as_ref()
            .map(|duration| match duration {
                UnrestrictedDoubleOrString::UnrestrictedDouble(double) => {
                    if *double < 0.0 || double.is_nan() {
                        Err(())
                    } else {
                        Ok(IterationDurationOrAuto::Duration(*double))
                    }
                },
                UnrestrictedDoubleOrString::String(string) => {
                    if string == "auto" {
                        Ok(IterationDurationOrAuto::Auto)
                    } else {
                        Err(())
                    }
                },
            })
            .transpose()
        else {
            return Err(Error::Type(
                c"\"duration\" must be a positive number".to_owned(),
            ));
        };

        // Step 4. If the easing member of input exists but cannot be parsed using the <easing-function> production [CSS-EASING-1],
        // throw a TypeError and abort this procedure.
        let Ok(easing) = input
            .easing
            .as_ref()
            .map(|easing| parse_easing(&self.window.Document(), &easing.str()))
            .transpose()
        else {
            return Err(Error::Type(
                c"\"easing\" is not a valid timing function".to_owned(),
            ));
        };

        // Step 5. Assign each member that exists in input to the corresponding timing property of effect as follows:
        // delay → start delay
        let mut specified_timing_properties = self.specified_timing_properties.borrow_mut();
        if let Some(start_delay) = input.delay {
            specified_timing_properties.start_delay = start_delay;
        }

        // endDelay → end delay
        if let Some(end_delay) = input.endDelay {
            specified_timing_properties.end_delay = end_delay;
        }

        // fill → fill mode
        if let Some(fill) = input.fill {
            specified_timing_properties.fill_mode = fill;
        }

        // iterationStart → iteration start
        if let Some(iteration_start) = input.iterationStart {
            specified_timing_properties.iteration_start = iteration_start;
        }

        // iterations → iteration count
        if let Some(iterations) = input.iterations {
            specified_timing_properties.iteration_count = iterations;
        }

        // duration → iteration duration
        if let Some(duration) = duration {
            specified_timing_properties.iteration_duration = duration;
        }

        // direction → playback direction
        if let Some(direction) = input.direction {
            specified_timing_properties.playback_direction = direction;
        }

        // easing → easing function
        if let Some(easing) = easing {
            specified_timing_properties.easing_function = easing;
        }
        Ok(())
    }
}

impl AnimationEffectMethods<crate::DomTypeHolder> for AnimationEffect {
    /// <https://drafts.csswg.org/web-animations-1/#dom-animationeffect-gettiming>
    fn GetTiming(&self) -> EffectTiming {
        // > Returns the specified timing properties for this animation effect.
        let specified_timing_properties = self.specified_timing_properties.borrow();
        EffectTiming {
            delay: specified_timing_properties.start_delay,
            direction: specified_timing_properties.playback_direction,
            duration: specified_timing_properties.iteration_duration.into(),
            easing: specified_timing_properties
                .easing_function
                .to_css_string()
                .into(),
            endDelay: specified_timing_properties.end_delay,
            fill: specified_timing_properties.fill_mode,
            iterationStart: specified_timing_properties.iteration_start,
            iterations: specified_timing_properties.iteration_count,
        }
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animationeffect-getcomputedtiming>
    fn GetComputedTiming(&self) -> ComputedEffectTiming {
        // > Returns the calculated timing properties for this animation effect.
        let end_time = self.end_time();
        let active_duration = self.active_duration();
        let animation = self.animation();
        let local_time = animation.as_ref().and_then(|animation| animation.current_time());
        let rate = animation.map_or(1., |animation| *animation.PlaybackRate());
        let progress = local_time.and_then(|time| self.progress_at(time, rate));
        let specified_timing_properties = self.specified_timing_properties.borrow();

        // > while getTiming() can return the string auto, getComputedTiming() must return a number
        // > corresponding to the calculated value of the iteration duration as defined in the description
        // > of the duration member of the EffectTiming interface.
        // > In this level of the specification, that simply means that an auto value is replaced by zero.
        let computed_duration = specified_timing_properties
            .iteration_duration
            .computed_value();

        // > likewise, while getTiming() can return the string auto, getComputedTiming() must return the
        // > specific FillMode used for timing calculations as defined in the description of the fill
        // > member of the EffectTiming interface.
        // > In this level of the specification, that simply means that an auto value is replaced by the none FillMode.
        let computed_fill_mode = if specified_timing_properties.fill_mode == FillMode::Auto {
            FillMode::None
        } else {
            specified_timing_properties.fill_mode
        };

        ComputedEffectTiming {
            parent: EffectTiming {
                delay: specified_timing_properties.start_delay,
                direction: specified_timing_properties.playback_direction,
                duration: UnrestrictedDoubleOrString::UnrestrictedDouble(computed_duration),
                easing: specified_timing_properties
                    .easing_function
                    .to_css_string()
                    .into(),
                endDelay: specified_timing_properties.end_delay,
                fill: computed_fill_mode,
                iterationStart: specified_timing_properties.iteration_start,
                iterations: specified_timing_properties.iteration_count,
            },
            endTime: Some(end_time),
            activeDuration: Some(active_duration),
            localTime: Some(local_time.and_then(Finite::new)),
            progress: Some(progress.and_then(|(progress, _)| Finite::new(progress))),
            currentIteration: Some(progress.map(|(_, iteration)| iteration)),
        }
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animationeffect-updatetiming>
    fn UpdateTiming(&self, timing: &OptionalEffectTiming) -> Fallible<()> {
        // > Updates the specified timing properties of this animation effect by performing the procedure
        // > to update the timing properties of an animation effect passing the timing parameter as input.
        self.update_the_timing_properties(timing)
    }
}

/// Parses an easing function out of any style sheet.
pub(crate) fn parse_easing(document: &Document, easing: &str) -> Result<TimingFunction, ()> {
    // None of these values should matter
    let urlextradata = document.url().into_url().into();
    let parser_context = parser_context_for_document(
        document,
        CssRuleType::Style,
        ParsingMode::DEFAULT,
        &urlextradata,
    );
    Parser::new(easing)
        .parse_entirely(|parser| TimingFunction::parse(&parser_context, parser))
        .map_err(|_| ())
}

#[derive(Clone, Copy, Debug, JSTraceable, MallocSizeOf)]
enum IterationDurationOrAuto {
    Duration(f64),
    Auto,
}

impl IterationDurationOrAuto {
    fn computed_value(&self) -> f64 {
        match self {
            IterationDurationOrAuto::Auto => 0.0,
            IterationDurationOrAuto::Duration(double) => *double,
        }
    }
}

impl From<IterationDurationOrAuto> for UnrestrictedDoubleOrString {
    fn from(value: IterationDurationOrAuto) -> Self {
        match value {
            IterationDurationOrAuto::Auto => {
                UnrestrictedDoubleOrString::String(DOMString::from_static("auto"))
            },
            IterationDurationOrAuto::Duration(double) => {
                UnrestrictedDoubleOrString::UnrestrictedDouble(double)
            },
        }
    }
}
