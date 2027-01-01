//! Container Views - Layout containers
//!
//! This module provides layout containers for arranging child views.

use crate::element::Element;
use crate::state::Listenable;
use crate::view::View;
use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use core::ops::Deref;

mod custom;
mod flow;
mod hstack;
mod measured;
mod vstack;
mod zstack;

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use {hstack::HStackRenderObject, vstack::VStackRenderObject};

pub use custom::{Layout, LayoutChild, LayoutChildren, LayoutValueKey, LayoutView};
pub use flow::FlowStack;
pub use hstack::HStack;
pub use vstack::VStack;
pub use zstack::ZStack;

/// What the views here are in the tree, for `backend::objects`.
pub(crate) mod objects {
    pub use super::zstack::{ZStackRenderObject};
}

/// Whether no child of a stack takes all the width or height there is. With
/// spacers a stack does so by itself.
fn hugs_content(children: &[Box<dyn Element>]) -> (bool, bool) {
    let children = children.iter().filter(|child| child.occupies_layout());
    let (fills_width, fills_height) = children.fold((false, false), |(width, height), child| {
        (width || child.fill_width(), height || child.fill_height())
    });
    (!fills_width, !fills_height)
}

/// Trait for tuples of Views
///
/// This trait allows containers to accept a variable number of child views
/// through tuples, providing static typing while maintaining flexibility.
///
/// # Examples
///
/// ```rust
/// use scarlet_ui_core::{Text, VStack};
///
/// let stack = VStack::new((
///     Text::new("Hello"),
///     Text::new("World"),
/// ));
/// ```
///
/// A tuple can have up to twelve views, and a `Vec<Box<dyn View>>` any number.
/// The macros such as [`vstack!`](crate::vstack) take any number, too.
pub trait ViewTuple {
    /// Create Elements for all views in this tuple
    fn create_elements(&self) -> Vec<Box<dyn Element>>;

    /// Clone all child View descriptions in tuple order.
    fn clone_views(&self) -> Vec<Box<dyn View>>;

    /// Collect all Listenable dependencies from views in this tuple
    fn collect_listenables<'a>(&'a self, collector: &mut Vec<&'a dyn Listenable>);

    /// The views in order, borrowed where that is possible.
    #[doc(hidden)]
    fn view_refs(&self) -> Vec<ViewRef<'_>> {
        self.clone_views().into_iter().map(ViewRef::Owned).collect()
    }
}

/// A view that is only looked at.
#[doc(hidden)]
pub enum ViewRef<'a> {
    Borrowed(&'a dyn View),
    Owned(Box<dyn View>),
}

impl Deref for ViewRef<'_> {
    type Target = dyn View;

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Borrowed(view) => *view,
            Self::Owned(view) => view.as_ref(),
        }
    }
}

// Implement ViewTuple for unit type (empty tuple)
impl ViewTuple for () {
    fn create_elements(&self) -> Vec<Box<dyn Element>> {
        Vec::new()
    }

    fn clone_views(&self) -> Vec<Box<dyn View>> {
        Vec::new()
    }

    fn collect_listenables<'a>(&'a self, _collector: &mut Vec<&'a dyn Listenable>) {
        // Empty tuple has no listenables
    }
}

/// A list of views of one type. Give items a `.key(...)` so that they keep their
/// identity, and can animate, when the list changes.
impl<V: View + Clone> ViewTuple for Vec<V> {
    fn create_elements(&self) -> Vec<Box<dyn Element>> {
        self.iter().map(|view| view.create_element()).collect()
    }

    fn clone_views(&self) -> Vec<Box<dyn View>> {
        self.iter().map(|view| view.clone_view()).collect()
    }

    fn collect_listenables<'a>(&'a self, collector: &mut Vec<&'a dyn Listenable>) {
        for view in self {
            collector.extend(view.listenables());
        }
    }

    fn view_refs(&self) -> Vec<ViewRef<'_>> {
        self.iter().map(|view| ViewRef::Borrowed(view)).collect()
    }
}

/// A list of views of different types.
impl ViewTuple for Vec<Box<dyn View>> {
    fn create_elements(&self) -> Vec<Box<dyn Element>> {
        self.iter().map(|view| view.create_element()).collect()
    }

    fn clone_views(&self) -> Vec<Box<dyn View>> {
        self.clone()
    }

    fn collect_listenables<'a>(&'a self, collector: &mut Vec<&'a dyn Listenable>) {
        for view in self {
            collector.extend(view.listenables());
        }
    }

    fn view_refs(&self) -> Vec<ViewRef<'_>> {
        self.iter()
            .map(|view| ViewRef::Borrowed(view.as_ref()))
            .collect()
    }
}

macro_rules! tuple_views {
    ($($view:ident $index:tt),+) => {
        impl<$($view: View),+> ViewTuple for ($($view,)+) {
            fn create_elements(&self) -> Vec<Box<dyn Element>> {
                vec![$(self.$index.create_element()),+]
            }

            fn clone_views(&self) -> Vec<Box<dyn View>> {
                vec![$(self.$index.clone_view()),+]
            }

            fn collect_listenables<'a>(&'a self, collector: &mut Vec<&'a dyn Listenable>) {
                $(collector.extend(self.$index.listenables());)+
            }

            fn view_refs(&self) -> Vec<ViewRef<'_>> {
                vec![$(ViewRef::Borrowed(&self.$index)),+]
            }
        }
    };
}

tuple_views!(V1 0);
tuple_views!(V1 0, V2 1);
tuple_views!(V1 0, V2 1, V3 2);
tuple_views!(V1 0, V2 1, V3 2, V4 3);
tuple_views!(V1 0, V2 1, V3 2, V4 3, V5 4);
tuple_views!(V1 0, V2 1, V3 2, V4 3, V5 4, V6 5);
tuple_views!(V1 0, V2 1, V3 2, V4 3, V5 4, V6 5, V7 6);
tuple_views!(V1 0, V2 1, V3 2, V4 3, V5 4, V6 5, V7 6, V8 7);
tuple_views!(V1 0, V2 1, V3 2, V4 3, V5 4, V6 5, V7 6, V8 7, V9 8);
tuple_views!(V1 0, V2 1, V3 2, V4 3, V5 4, V6 5, V7 6, V8 7, V9 8, V10 9);
tuple_views!(V1 0, V2 1, V3 2, V4 3, V5 4, V6 5, V7 6, V8 7, V9 8, V10 9, V11 10);
tuple_views!(V1 0, V2 1, V3 2, V4 3, V5 4, V6 5, V7 6, V8 7, V9 8, V10 9, V11 10, V12 11);
