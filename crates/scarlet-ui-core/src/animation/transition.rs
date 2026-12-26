//! How a view enters and leaves the tree.

use super::Animation;
use crate::geometry::Alignment;

/// A side of a view, used by movement transitions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Edge {
    Top,
    Bottom,
    Leading,
    Trailing,
}

impl Edge {
    fn opposite(self) -> Self {
        match self {
            Self::Top => Self::Bottom,
            Self::Bottom => Self::Top,
            Self::Leading => Self::Trailing,
            Self::Trailing => Self::Leading,
        }
    }
}

/// Appearance of a view that is entirely removed: opacity, a logical-unit
/// translation, a translation in multiples of the view's own size, a scale,
/// then clockwise degrees.
pub(crate) type Presentation = [f32; 7];
/// Appearance of a view that is entirely present.
pub(crate) const IDENTITY: Presentation = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Effect {
    pub hidden: Presentation,
    /// The point that scaling and rotation keep in place.
    pub anchor: Option<Alignment>,
    pub animation: Option<Animation>,
}

/// The appearance a view animates from when inserted and to when removed.
///
/// Attach one with [`ViewExt::transition`](crate::ViewExt::transition). It runs
/// when the insertion or removal happens under an animation, for example inside
/// [`with_animation`](crate::with_animation), or when the transition carries its
/// own [`animation`](Self::animation).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transition {
    pub(crate) insertion: Effect,
    pub(crate) removal: Effect,
}

impl Transition {
    const fn hidden(hidden: Presentation) -> Self {
        let effect = Effect {
            hidden,
            anchor: None,
            animation: None,
        };
        Self {
            insertion: effect,
            removal: effect,
        }
    }

    /// Appear and disappear immediately, even under an animation.
    pub const fn identity() -> Self {
        Self::hidden(IDENTITY)
    }

    /// Fade in and out.
    pub const fn opacity() -> Self {
        Self::hidden([0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0])
    }

    /// Move from and to a displacement in logical units. Non-finite components
    /// become zero.
    pub fn offset(x: f32, y: f32) -> Self {
        let finite = |value: f32| if value.is_finite() { value } else { 0.0 };
        Self::hidden([1.0, finite(x), finite(y), 0.0, 0.0, 1.0, 0.0])
    }

    /// Move in from `edge` and out toward it by the view's own size. The view is
    /// not clipped; clip the container to hide the travel.
    pub const fn move_edge(edge: Edge) -> Self {
        let (x, y) = match edge {
            Edge::Top => (0.0, -1.0),
            Edge::Bottom => (0.0, 1.0),
            Edge::Leading => (-1.0, 0.0),
            Edge::Trailing => (1.0, 0.0),
        };
        Self::hidden([1.0, 0.0, 0.0, x, y, 1.0, 0.0])
    }

    /// Grow from `scale` times the full size and shrink back to it, around the
    /// center unless [`anchor`](Self::anchor) moves it. A non-finite scale
    /// becomes one.
    pub fn scale(scale: f32) -> Self {
        let scale = if scale.is_finite() { scale } else { 1.0 };
        Self::hidden([1.0, 0.0, 0.0, 0.0, 0.0, scale, 0.0])
    }

    /// Turn in from `degrees` clockwise and back out to them, around the center
    /// unless [`anchor`](Self::anchor) moves it. A non-finite angle becomes zero.
    pub fn rotation(degrees: f32) -> Self {
        let degrees = if degrees.is_finite() { degrees } else { 0.0 };
        Self::hidden([1.0, 0.0, 0.0, 0.0, 0.0, 1.0, degrees])
    }

    /// Scale and rotate around this point of the view.
    pub const fn anchor(mut self, anchor: Alignment) -> Self {
        self.insertion.anchor = Some(anchor);
        self.removal.anchor = Some(anchor);
        self
    }

    /// Move in from the leading edge and out toward the trailing edge.
    pub const fn slide() -> Self {
        Self::asymmetric(
            Self::move_edge(Edge::Leading),
            Self::move_edge(Edge::Trailing),
        )
    }

    /// Fade and move in from `edge`, and fade and move out the opposite way.
    pub fn push(from: Edge) -> Self {
        Self::asymmetric(Self::move_edge(from), Self::move_edge(from.opposite()))
            .combined(Self::opacity())
    }

    /// Use one transition for insertion and another for removal.
    pub const fn asymmetric(insertion: Self, removal: Self) -> Self {
        Self {
            insertion: insertion.insertion,
            removal: removal.removal,
        }
    }

    /// Apply both transitions at once: opacities and scales multiply, movements
    /// and rotations add. An animation or anchor attached to `other` replaces
    /// one attached to `self`.
    pub fn combined(self, other: Self) -> Self {
        let combine = |a: Effect, b: Effect| {
            let mut hidden = a.hidden;
            for (index, (value, other)) in hidden.iter_mut().zip(b.hidden).enumerate() {
                match index {
                    0 | 5 => *value *= other,
                    _ => *value += other,
                }
            }
            Effect {
                hidden,
                anchor: b.anchor.or(a.anchor),
                animation: b.animation.or(a.animation),
            }
        };
        Self {
            insertion: combine(self.insertion, other.insertion),
            removal: combine(self.removal, other.removal),
        }
    }

    /// Run with `animation` instead of the one in effect at the change, and even
    /// when there is none. [`without_animation`](crate::without_animation) still
    /// suppresses it. Repetition is ignored, since a transition has to end.
    pub const fn animation(mut self, animation: Animation) -> Self {
        self.insertion.animation = Some(animation);
        self.removal.animation = Some(animation);
        self
    }
}
