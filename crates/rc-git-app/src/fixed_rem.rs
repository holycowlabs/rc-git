//! An element that lays out and draws its child at [`style::REM`], whatever the text zoom: the
//! window chrome (toolbar, tab strip) keeps its size, and so do the rem-sized gpui-component
//! buttons and the [`style::zoomed`] text inside it.

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, Window,
};

use crate::style;

/// See the module documentation.
pub struct FixedRem {
    child: AnyElement,
}

/// `child`, drawn at Actual Size.
pub fn fixed_rem(child: impl IntoElement) -> FixedRem {
    FixedRem {
        child: child.into_any_element(),
    }
}

impl IntoElement for FixedRem {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for FixedRem {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let child = &mut self.child;
        let layout =
            window.with_rem_size(Some(style::REM), |window| child.request_layout(window, cx));
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let child = &mut self.child;
        window.with_rem_size(Some(style::REM), |window| {
            child.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let child = &mut self.child;
        window.with_rem_size(Some(style::REM), |window| child.paint(window, cx));
    }
}
