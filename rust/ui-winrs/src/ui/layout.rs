//! Flexbox layout for the Fluent shell, computed with Taffy.
//!
//! 48 px navigation rail, page header, a status + storage row, then the
//! devices/activity row. Everything is in DIPs; the renderer maps DIPs to
//! monitor pixels once.

use taffy::prelude::*;
use taffy::{AvailableSpace, Rect as TaffyRect, TaffyTree};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Shell {
    pub nav: Rect,
    #[allow(dead_code)] // used by tests and hit-testing helpers
    pub content: Rect,
    pub header: Rect,
    /// Zero height when no info bar is shown.
    pub infobar: Rect,
    pub status: Rect,
    /// Zero width when the storage summary is folded into the status card.
    pub storage: Rect,
    pub folded: bool,
    pub devices: Rect,
    pub activity: Rect,
}

fn fixed(height: f32) -> Style {
    Style {
        display: Display::Flex,
        size: Size {
            width: Dimension::percent(1.0),
            height: Dimension::length(height),
        },
        ..Default::default()
    }
}

fn padding(all: f32) -> TaffyRect<LengthPercentage> {
    TaffyRect {
        left: LengthPercentage::length(all),
        right: LengthPercentage::length(all),
        top: LengthPercentage::length(all),
        bottom: LengthPercentage::length(all),
    }
}

fn gaps(all: f32) -> Size<LengthPercentage> {
    Size {
        width: LengthPercentage::length(all),
        height: LengthPercentage::length(all),
    }
}

fn node_rect(tree: &TaffyTree<()>, node: NodeId, origin: (f32, f32)) -> Rect {
    let layout = tree.layout(node).expect("layout exists");
    Rect {
        x: origin.0 + layout.location.x,
        y: origin.1 + layout.location.y,
        w: layout.size.width,
        h: layout.size.height,
    }
}

/// Computes the shell for a client area of `width` x `height` in DIPs.
///
/// `info` inserts the 44 px Fluent InfoBar between the page header and the
/// status row.
pub fn compute(width: f32, height: f32, info: bool) -> Shell {
    use crate::ui::theme as t;

    let mut tree: TaffyTree<()> = TaffyTree::new();

    let nav = tree
        .new_leaf(Style {
            display: Display::Flex,
            size: Size {
                width: Dimension::length(t::NAV_WIDTH),
                height: Dimension::percent(1.0),
            },
            flex_shrink: 0.0,
            ..Default::default()
        })
        .expect("nav");

    let header = tree
        .new_leaf(fixed(t::HEADER_HEIGHT))
        .expect("header");

    let inner_width = width - t::NAV_WIDTH - t::PAGE_PADDING * 2.0;
    let folded = inner_width < t::WIDE_BREAKPOINT;

    let status = tree
        .new_leaf(if folded {
            Style {
                display: Display::Flex,
                size: Size {
                    width: Dimension::percent(1.0),
                    height: Dimension::length(t::STATUS_FOLDED_HEIGHT),
                },
                ..Default::default()
            }
        } else {
            Style {
                display: Display::Flex,
                flex_grow: 1.0,
                flex_basis: Dimension::length(0.0),
                size: Size {
                    width: Dimension::auto(),
                    height: Dimension::percent(1.0),
                },
                ..Default::default()
            }
        })
        .expect("status");

    let (summary, storage) = if folded {
        (status, None)
    } else {
        let storage = tree
            .new_leaf(Style {
                display: Display::Flex,
                size: Size {
                    width: Dimension::length(t::STORAGE_WIDTH),
                    height: Dimension::percent(1.0),
                },
                flex_shrink: 0.0,
                ..Default::default()
            })
            .expect("storage");
        let summary = tree
            .new_with_children(
                Style {
                    display: Display::Flex,
                    flex_direction: FlexDirection::Row,
                    size: Size {
                        width: Dimension::percent(1.0),
                        height: Dimension::length(t::HERO_HEIGHT),
                    },
                    gap: gaps(t::PAGE_GAP),
                    ..Default::default()
                },
                &[status, storage],
            )
            .expect("summary row");
        (summary, Some(storage))
    };

    let devices = tree
        .new_leaf(Style {
            display: Display::Flex,
            size: Size {
                width: Dimension::length(t::PANEL_WIDTH),
                height: Dimension::percent(1.0),
            },
            flex_shrink: 0.0,
            ..Default::default()
        })
        .expect("devices");
    let activity = tree
        .new_leaf(Style {
            display: Display::Flex,
            flex_grow: 1.0,
            flex_basis: Dimension::length(0.0),
            size: Size {
                width: Dimension::auto(),
                height: Dimension::percent(1.0),
            },
            ..Default::default()
        })
        .expect("activity");
    let bottom = tree
        .new_with_children(
            Style {
                display: Display::Flex,
                flex_direction: FlexDirection::Row,
                flex_grow: 1.0,
                flex_basis: Dimension::length(0.0),
                size: Size {
                    width: Dimension::percent(1.0),
                    height: Dimension::auto(),
                },
                gap: gaps(t::PAGE_GAP),
                ..Default::default()
            },
            &[devices, activity],
        )
        .expect("bottom row");

    let infobar = info.then(|| tree.new_leaf(fixed(44.0)).expect("infobar"));

    let mut children = vec![header];
    if let Some(infobar) = infobar {
        children.push(infobar);
    }
    children.extend([summary, bottom]);

    let content = tree
        .new_with_children(
            Style {
                display: Display::Flex,
                flex_direction: FlexDirection::Column,
                flex_grow: 1.0,
                flex_basis: Dimension::length(0.0),
                size: Size {
                    width: Dimension::auto(),
                    height: Dimension::percent(1.0),
                },
                padding: padding(t::PAGE_PADDING),
                gap: gaps(t::PAGE_GAP),
                ..Default::default()
            },
            &children,
        )
        .expect("content");

    let root = tree
        .new_with_children(
            Style {
                display: Display::Flex,
                flex_direction: FlexDirection::Row,
                size: Size {
                    width: Dimension::percent(1.0),
                    height: Dimension::percent(1.0),
                },
                ..Default::default()
            },
            &[nav, content],
        )
        .expect("root");

    tree.compute_layout(
        root,
        Size {
            width: AvailableSpace::Definite(width),
            height: AvailableSpace::Definite(height),
        },
    )
    .expect("layout");

    let nav_rect = node_rect(&tree, nav, (0.0, 0.0));
    let content_rect = node_rect(&tree, content, (0.0, 0.0));
    let header_rect = node_rect(&tree, header, (content_rect.x, content_rect.y));
    let infobar_rect = infobar
        .map(|node| node_rect(&tree, node, (content_rect.x, content_rect.y)))
        .unwrap_or_default();
    let summary_rect = node_rect(&tree, summary, (content_rect.x, content_rect.y));
    let (status_rect, storage_rect) = if folded {
        (summary_rect, Rect::default())
    } else {
        (
            node_rect(&tree, status, (summary_rect.x, summary_rect.y)),
            node_rect(
                &tree,
                storage.expect("storage node"),
                (summary_rect.x, summary_rect.y),
            ),
        )
    };
    let bottom_rect = node_rect(&tree, bottom, (content_rect.x, content_rect.y));
    let devices_rect = node_rect(&tree, devices, (bottom_rect.x, bottom_rect.y));
    let activity_rect = node_rect(&tree, activity, (bottom_rect.x, bottom_rect.y));

    Shell {
        nav: nav_rect,
        content: content_rect,
        header: header_rect,
        infobar: infobar_rect,
        status: status_rect,
        storage: storage_rect,
        folded,
        devices: devices_rect,
        activity: activity_rect,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_at_1024x768() {
        let shell = compute(1024.0, 768.0, false);
        assert_eq!(shell.nav.w, 48.0);
        assert_eq!(shell.nav.h, 768.0);
        assert_eq!(shell.content.x, 48.0);
        assert_eq!(shell.content.w, 976.0);
        assert_eq!(shell.header.y, 24.0);
        assert_eq!(shell.header.h, 64.0);
        assert_eq!(shell.status.y, 104.0);
        assert_eq!(shell.status.h, 168.0);
        assert_eq!(shell.status.x, 72.0);
        assert_eq!(shell.status.w, 612.0);
        assert!(!shell.folded);
        assert_eq!(shell.storage.x, 700.0);
        assert_eq!(shell.storage.w, 300.0);
        assert_eq!(shell.devices.y, 288.0);
        assert_eq!(shell.devices.h, 456.0);
        assert_eq!(shell.devices.w, 320.0);
        assert_eq!(shell.devices.x, 72.0);
        assert_eq!(shell.activity.x, 408.0);
        assert_eq!(shell.activity.w, 592.0);
    }

    #[test]
    fn shell_minimum_960x700() {
        let shell = compute(960.0, 700.0, false);
        assert_eq!(shell.status.w, 548.0);
        assert_eq!(shell.storage.x, 636.0);
        assert_eq!(shell.activity.w, 528.0);
        assert_eq!(shell.devices.h, 388.0);
    }

    #[test]
    fn shell_at_819x614_is_folded() {
        let shell = compute(819.0, 614.0, false);
        assert!(shell.folded);
        assert_eq!(shell.status.x, 72.0);
        assert_eq!(shell.status.w, 723.0);
        assert_eq!(shell.status.h, 184.0);
        assert_eq!(shell.storage.w, 0.0);
        assert_eq!(shell.devices.y, 304.0);
        assert_eq!(shell.devices.h, 286.0);
        assert_eq!(shell.activity.w, 387.0);
    }

    #[test]
    fn shell_at_768x560_is_folded() {
        let shell = compute(768.0, 560.0, false);
        assert!(shell.folded);
        assert_eq!(shell.status.w, 672.0);
        assert_eq!(shell.devices.h, 232.0);
        assert_eq!(shell.activity.w, 336.0);
    }

    #[test]
    fn folded_with_info_bar_still_fits() {
        let shell = compute(768.0, 560.0, true);
        assert!(shell.folded);
        assert_eq!(shell.status.y, 164.0);
        assert_eq!(shell.status.h, 184.0);
        assert_eq!(shell.devices.y, 364.0);
        assert_eq!(shell.devices.h, 172.0);
    }

    #[test]
    fn shell_with_info_bar() {
        let shell = compute(1024.0, 768.0, true);
        assert_eq!(shell.infobar.y, 104.0);
        assert_eq!(shell.infobar.h, 44.0);
        assert_eq!(shell.status.y, 164.0);
        assert_eq!(shell.devices.y, 348.0);
        assert_eq!(shell.devices.h, 396.0);
    }
}
