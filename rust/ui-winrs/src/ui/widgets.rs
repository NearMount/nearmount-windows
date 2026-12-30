//! Widget geometry, hit areas and flyout menus. Shared by paint and input so the
//! two can never disagree about where a control is.

use crate::ui::about;
use crate::ui::icons;
use crate::ui::layout::{Rect, Shell};
use crate::ui::theme;
use crate::ui::state::{
    Action, Connection, DRIVE_MENU_VISIBLE_ROWS, MenuKind, UiState, View, WidgetId,
};

pub const MENU_WIDTH: f32 = 208.0;
pub const MENU_ITEM_HEIGHT: f32 = 32.0;
pub const MENU_PADDING: f32 = 4.0;

#[derive(Clone, Copy, Debug)]
pub struct HitArea {
    pub id: WidgetId,
    pub rect: Rect,
}

#[derive(Clone, Copy)]
pub struct MenuEntry {
    pub glyph: &'static str,
    pub label: &'static str,
    pub action: Action,
}

static HEADER_MENU: [MenuEntry; 3] = [
    MenuEntry {
        glyph: icons::SETTINGS,
        label: "Ayarlar",
        action: Action::Navigate(View::Settings),
    },
    MenuEntry {
        glyph: icons::HISTORY,
        label: "Son işlemler",
        action: Action::Navigate(View::Activity),
    },
    MenuEntry {
        glyph: icons::INFO,
        label: "Hakkında",
        action: Action::About,
    },
];

static DEVICES_MENU: [MenuEntry; 1] = [MenuEntry {
    glyph: icons::ADD,
    label: "Cihaz ekle",
    action: Action::AddDevice,
}];

static ACTIVITY_MENU: [MenuEntry; 2] = [
    MenuEntry {
        glyph: icons::HISTORY,
        label: "Son işlemleri aç",
        action: Action::Navigate(View::Activity),
    },
    MenuEntry {
        glyph: icons::TRASH,
        label: "Geçmişi temizle",
        action: Action::ClearActivity,
    },
];

pub fn menu_entries(kind: MenuKind) -> &'static [MenuEntry] {
    match kind {
        MenuKind::Header => &HEADER_MENU,
        MenuKind::Devices => &DEVICES_MENU,
        MenuKind::Activity => &ACTIVITY_MENU,
    }
}

pub fn nav_cell(shell: &Shell, index: usize) -> Rect {
    Rect {
        x: shell.nav.x + 8.0,
        y: shell.nav.y + 8.0 + index as f32 * 48.0,
        w: 32.0,
        h: 40.0,
    }
}

pub fn saved_card(shell: &Shell) -> Rect {
    full_content(shell)
}

pub fn saved_row(card: Rect, index: usize) -> Rect {
    Rect {
        x: card.x + 12.0,
        y: card.y + 12.0 + index as f32 * 64.0,
        w: card.w - 24.0,
        h: 56.0,
    }
}

pub fn saved_forget(card: Rect, index: usize) -> Rect {
    let row = saved_row(card, index);
    Rect {
        x: row.right() - 88.0,
        y: row.y + 12.0,
        w: 72.0,
        h: 32.0,
    }
}

pub fn nav_footer(shell: &Shell) -> Rect {
    Rect {
        x: shell.nav.x + 8.0,
        y: shell.nav.y + shell.nav.h - 56.0,
        w: 32.0,
        h: 40.0,
    }
}

/// About sits in the bottom group directly above Settings.
pub fn nav_about(shell: &Shell) -> Rect {
    let footer = nav_footer(shell);
    Rect {
        x: footer.x,
        y: footer.y - 48.0,
        w: footer.w,
        h: footer.h,
    }
}

pub fn header_primary(shell: &Shell) -> Rect {
    Rect {
        x: shell.header.x + shell.header.w - 68.0,
        y: shell.header.y + 16.0,
        w: 32.0,
        h: 32.0,
    }
}

pub fn header_secondary(shell: &Shell) -> Rect {
    Rect {
        x: shell.header.x + shell.header.w - 32.0,
        y: shell.header.y + 16.0,
        w: 32.0,
        h: 32.0,
    }
}

fn devices_button(shell: &Shell) -> Rect {
    Rect {
        x: shell.devices.x + (shell.devices.w - 128.0) / 2.0,
        y: shell.devices.y + shell.devices.h - 16.0 - 32.0,
        w: 128.0,
        h: 32.0,
    }
}

pub fn status_secondary(shell: &Shell) -> Rect {
    if shell.folded {
        Rect { x: shell.status.right() - 16.0 - 268.0, y: shell.status.y + 44.0, w: 128.0, h: 32.0 }
    } else {
        Rect { x: shell.status.x + 16.0, y: shell.status.bottom() - 48.0, w: 128.0, h: 32.0 }
    }
}

pub fn status_primary(shell: &Shell) -> Rect {
    let secondary = status_secondary(shell);
    Rect { x: secondary.x + secondary.w + 8.0, y: secondary.y, w: 132.0, h: 32.0 }
}

pub fn device_row(shell: &Shell, index: usize) -> Rect {
    Rect {
        x: shell.devices.x + 8.0,
        y: shell.devices.y + 44.0 + index as f32 * 56.0,
        w: shell.devices.w - 16.0,
        h: 56.0,
    }
}

pub fn devices_add(shell: &Shell) -> Rect {
    devices_button(shell)
}

pub fn activity_open(shell: &Shell) -> Rect {
    Rect {
        x: shell.activity.right() - 16.0 - 120.0,
        y: shell.activity.bottom() - 44.0,
        w: 120.0,
        h: 32.0,
    }
}

pub fn section_more(card: Rect) -> Rect {
    Rect {
        x: card.x + card.w - 16.0 - 28.0,
        y: card.y + 10.0,
        w: 28.0,
        h: 28.0,
    }
}

pub fn info_close(shell: &Shell) -> Rect {
    Rect {
        x: shell.infobar.x + shell.infobar.w - 16.0 - 28.0,
        y: shell.infobar.y + 8.0,
        w: 28.0,
        h: 28.0,
    }
}

pub fn full_content(shell: &Shell) -> Rect {
    let right = if shell.folded {
        shell.status.right()
    } else {
        shell.storage.right()
    };
    Rect {
        x: shell.status.x,
        y: shell.status.y,
        w: right - shell.status.x,
        h: shell.devices.bottom() - shell.status.y,
    }
}

pub fn settings_cards(shell: &Shell) -> (Rect, Rect) {
    let body = full_content(shell);
    let height = theme::SETTINGS_CARD_HEIGHT;
    if shell.folded {
        let left = Rect {
            x: body.x,
            y: body.y,
            w: body.w,
            h: height,
        };
        let right = Rect {
            x: body.x,
            y: body.y + height + 16.0,
            w: body.w,
            h: height,
        };
        (left, right)
    } else {
        let width = (body.w - 16.0) / 2.0;
        let left = Rect {
            x: body.x,
            y: body.y,
            w: width,
            h: height,
        };
        let right = Rect {
            x: body.x + width + 16.0,
            y: body.y,
            w: width,
            h: height,
        };
        (left, right)
    }
}

pub const ABOUT_INSET: f32 = 24.0;
pub const ABOUT_GRID_TOP: f32 = 126.0;
pub const ABOUT_ROW_HEIGHT: f32 = 48.0;
pub const ABOUT_CELL_HEIGHT: f32 = 44.0;
pub const ABOUT_COL_GAP: f32 = 16.0;

pub fn about_card(shell: &Shell) -> Rect {
    full_content(shell)
}

pub fn about_link(shell: &Shell, index: usize) -> Rect {
    let card = about_card(shell);
    let inner_x = card.x + ABOUT_INSET;
    let inner_w = card.w - ABOUT_INSET * 2.0;
    let col_w = (inner_w - ABOUT_COL_GAP) / 2.0;
    let col = index % 2;
    let row = index / 2;
    Rect {
        x: inner_x + col as f32 * (col_w + ABOUT_COL_GAP),
        y: card.y + ABOUT_INSET + ABOUT_GRID_TOP + row as f32 * ABOUT_ROW_HEIGHT,
        w: col_w,
        h: ABOUT_CELL_HEIGHT,
    }
}

pub fn about_download(shell: &Shell) -> Rect {
    let repository = about_repository(shell);
    Rect {
        x: repository.x - 8.0 - 178.0,
        y: repository.y,
        w: 178.0,
        h: repository.h,
    }
}

pub fn about_repository(shell: &Shell) -> Rect {
    let card = about_card(shell);
    Rect {
        x: card.right() - ABOUT_INSET - 108.0,
        y: card.y + ABOUT_INSET + 8.0,
        w: 108.0,
        h: 32.0,
    }
}

pub fn about_update_check(shell: &Shell) -> Rect {
    let card = about_card(shell);
    Rect {
        x: card.right() - ABOUT_INSET - 212.0,
        y: card.bottom() - 40.0,
        w: 212.0,
        h: 32.0,
    }
}

pub fn about_update_startup(shell: &Shell) -> Rect {
    let card = about_card(shell);
    let check = about_update_check(shell);
    Rect {
        x: card.x + ABOUT_INSET,
        y: check.y,
        w: (check.x - 16.0 - (card.x + ABOUT_INSET)).max(140.0),
        h: 32.0,
    }
}

pub const UPDATE_DIALOG_WIDTH: f32 = 460.0;

pub fn update_dialog_rect(shell: &Shell, offer_skip: bool) -> Rect {
    let client_w = shell.content.right().max(UPDATE_DIALOG_WIDTH + 24.0);
    let client_h = shell.nav.h.max(1.0);
    let height = if offer_skip { 442.0 } else { 406.0 };
    Rect {
        x: ((client_w - UPDATE_DIALOG_WIDTH) / 2.0).max(12.0),
        y: ((client_h - height) / 2.0).max(12.0),
        w: UPDATE_DIALOG_WIDTH,
        h: height,
    }
}

fn update_dialog_buttons_y(dialog: Rect, offer_skip: bool) -> f32 {
    dialog.y + if offer_skip { 382.0 } else { 346.0 }
}

pub fn update_dialog_close_button(shell: &Shell, offer_skip: bool) -> Rect {
    let dialog = update_dialog_rect(shell, offer_skip);
    Rect {
        x: dialog.right() - 24.0 - 118.0,
        y: update_dialog_buttons_y(dialog, offer_skip),
        w: 118.0,
        h: 36.0,
    }
}

pub fn update_dialog_install_button(shell: &Shell, offer_skip: bool) -> Rect {
    let close = update_dialog_close_button(shell, offer_skip);
    Rect {
        x: close.x - 8.0 - 176.0,
        y: close.y,
        w: 176.0,
        h: 36.0,
    }
}

pub fn update_dialog_skip_row(shell: &Shell, offer_skip: bool) -> Rect {
    if !offer_skip {
        return Rect::default();
    }
    let dialog = update_dialog_rect(shell, true);
    Rect {
        x: dialog.x + 24.0,
        y: dialog.y + 298.0,
        w: dialog.w - 48.0,
        h: 28.0,
    }
}

pub fn settings_row(card: Rect, index: usize) -> Rect {
    Rect {
        x: card.x + 8.0,
        y: card.y + 36.0 + index as f32 * 52.0,
        w: card.w - 16.0,
        h: 52.0,
    }
}

pub fn settings_control(card: Rect, index: usize, width: f32) -> Rect {
    let row = settings_row(card, index);
    Rect {
        x: row.right() - 16.0 - width,
        y: row.y + 10.0,
        w: width,
        h: 32.0,
    }
}

pub const DRIVE_MENU_WIDTH: f32 = 88.0;
pub const DRIVE_MENU_ITEM_HEIGHT: f32 = 32.0;
pub const DRIVE_MENU_PADDING: f32 = 4.0;

pub fn drive_menu_rect(shell: &Shell, state: &UiState) -> Option<Rect> {
    if state.view != View::Settings || !state.drive_menu_open {
        return None;
    }
    let (_, right) = settings_cards(shell);
    let anchor = settings_control(right, 1, 64.0);
    let choices = state.drive_choices();
    let rows = choices.len().clamp(1, DRIVE_MENU_VISIBLE_ROWS);
    let height = rows as f32 * DRIVE_MENU_ITEM_HEIGHT + DRIVE_MENU_PADDING * 2.0;
    let x = (anchor.right() - DRIVE_MENU_WIDTH).max(shell.content.x + 8.0);
    let mut y = anchor.bottom() + 4.0;
    if y + height > shell.content.bottom() - 8.0 {
        y = (anchor.y - height - 4.0).max(shell.content.y + 8.0);
    }
    Some(Rect {
        x,
        y,
        w: DRIVE_MENU_WIDTH,
        h: height,
    })
}

pub fn drive_menu_item_rect(menu: Rect, slot: usize) -> Rect {
    Rect {
        x: menu.x + DRIVE_MENU_PADDING,
        y: menu.y + DRIVE_MENU_PADDING + slot as f32 * DRIVE_MENU_ITEM_HEIGHT,
        w: menu.w - DRIVE_MENU_PADDING * 2.0 - 8.0,
        h: DRIVE_MENU_ITEM_HEIGHT,
    }
}

pub fn sheet(shell: &Shell) -> Rect {
    let width = 400.0f32.min(shell.content.w - 32.0);
    let height = 328.0;
    Rect {
        x: shell.content.right() - width - 16.0,
        y: shell.content.bottom() - height - 16.0,
        w: width,
        h: height,
    }
}

pub fn sheet_close(s: Rect) -> Rect {
    Rect { x: s.right() - 44.0, y: s.y + 12.0, w: 28.0, h: 28.0 }
}

pub fn sheet_primary(s: Rect) -> Rect {
    Rect { x: s.x + 24.0, y: s.bottom() - 60.0, w: 132.0, h: 36.0 }
}

pub fn sheet_secondary(s: Rect) -> Rect {
    let p = sheet_primary(s);
    Rect { x: p.right() + 8.0, y: p.y, w: 132.0, h: 36.0 }
}

pub fn sheet_auto(s: Rect) -> Rect {
    Rect { x: s.x + 16.0, y: s.bottom() - 128.0, w: s.w - 32.0, h: 40.0 }
}

fn anchor_id(kind: MenuKind) -> WidgetId {
    match kind {
        MenuKind::Header => WidgetId::HeaderSecondary,
        MenuKind::Devices => WidgetId::DevicesMore,
        MenuKind::Activity => WidgetId::ActivityMore,
    }
}

pub fn menu_rect(anchor: Rect, shell: &Shell, kind: MenuKind) -> Rect {
    let entries = menu_entries(kind);
    let height = entries.len() as f32 * MENU_ITEM_HEIGHT + MENU_PADDING * 2.0;
    let left = shell.nav.x + shell.nav.w + 8.0;
    let right = shell.header.x + shell.header.w - 8.0;
    let mut x = anchor.x + anchor.w - MENU_WIDTH;
    x = x.clamp(left, (right - MENU_WIDTH).max(left));
    let mut y = anchor.y + anchor.h + 4.0;
    let bottom = shell.devices.y + shell.devices.h - 8.0;
    if y + height > bottom {
        y = (anchor.y - height - 4.0).max(shell.header.y);
    }
    Rect {
        x,
        y,
        w: MENU_WIDTH,
        h: height,
    }
}

pub fn menu_item_rect(menu: Rect, index: usize) -> Rect {
    Rect {
        x: menu.x + MENU_PADDING,
        y: menu.y + MENU_PADDING + index as f32 * MENU_ITEM_HEIGHT,
        w: menu.w - MENU_PADDING * 2.0,
        h: MENU_ITEM_HEIGHT,
    }
}

/// Every interactive rectangle in visual order, menus last (topmost).
pub fn layout(shell: &Shell, state: &UiState) -> Vec<HitArea> {
    let mut hits = Vec::with_capacity(16);

    if let Some(prompt) = state.update.prompt.as_ref() {
        hits.push(HitArea {
            id: WidgetId::UpdateInstall,
            rect: update_dialog_install_button(shell, prompt.offer_skip),
        });
        hits.push(HitArea {
            id: WidgetId::UpdateNotNow,
            rect: update_dialog_close_button(shell, prompt.offer_skip),
        });
        if prompt.offer_skip {
            hits.push(HitArea {
                id: WidgetId::UpdateDialogSkip,
                rect: update_dialog_skip_row(shell, true),
            });
        }
        return hits;
    }

    hits.push(HitArea {
        id: WidgetId::Nav(View::Connection),
        rect: nav_cell(shell, 0),
    });
    hits.push(HitArea {
        id: WidgetId::Nav(View::Activity),
        rect: nav_cell(shell, 1),
    });
    hits.push(HitArea {
        id: WidgetId::Nav(View::Saved),
        rect: nav_cell(shell, 2),
    });
    hits.push(HitArea {
        id: WidgetId::Nav(View::About),
        rect: nav_about(shell),
    });
    hits.push(HitArea {
        id: WidgetId::Nav(View::Settings),
        rect: nav_footer(shell),
    });

    match state.view {
        View::Connection => {
            hits.push(HitArea {
                id: WidgetId::HeaderPrimary,
                rect: header_primary(shell),
            });
            hits.push(HitArea {
                id: WidgetId::HeaderSecondary,
                rect: header_secondary(shell),
            });
            match state.connection {
                Connection::Connecting => {
                    hits.push(HitArea { id: WidgetId::StatusSecondary, rect: status_secondary(shell) });
                }
                Connection::Mounted(_) => {
                    hits.push(HitArea { id: WidgetId::StatusPrimary, rect: status_primary(shell) });
                    hits.push(HitArea { id: WidgetId::StatusSecondary, rect: status_secondary(shell) });
                }
                Connection::Error(_) => {
                    hits.push(HitArea { id: WidgetId::StatusPrimary, rect: status_primary(shell) });
                }
                Connection::Idle => {}
            }
            if state.devices.is_empty() {
                hits.push(HitArea { id: WidgetId::DevicesAdd, rect: devices_add(shell) });
            } else {
                let rows = ((shell.devices.h - 52.0) / 56.0).floor() as usize;
                for index in 0..state.devices.len().min(rows.max(1)) {
                    hits.push(HitArea { id: WidgetId::DeviceRow(index as u8), rect: device_row(shell, index) });
                }
            }
            hits.push(HitArea {
                id: WidgetId::DevicesMore,
                rect: section_more(shell.devices),
            });
            hits.push(HitArea {
                id: WidgetId::ActivityMore,
                rect: section_more(shell.activity),
            });
            if !state.activities.is_empty() {
                hits.push(HitArea {
                    id: WidgetId::ActivityOpen,
                    rect: activity_open(shell),
                });
            }
        }
        View::Saved => {
            let card = saved_card(shell);
            let rows = ((card.h - 16.0) / 64.0).floor() as usize;
            for index in 0..state.saved.len().min(rows.max(1)) {
                hits.push(HitArea {
                    id: WidgetId::SavedForget(index as u8),
                    rect: saved_forget(card, index),
                });
            }
        }
        View::About => {
            hits.push(HitArea {
                id: WidgetId::AboutDownload,
                rect: about_download(shell),
            });
            hits.push(HitArea {
                id: WidgetId::AboutRepository,
                rect: about_repository(shell),
            });
            for index in 0..about::LIBRARIES.len() {
                hits.push(HitArea {
                    id: WidgetId::AboutLink(index as u8),
                    rect: about_link(shell, index),
                });
            }
            hits.push(HitArea {
                id: WidgetId::UpdateCheck,
                rect: about_update_check(shell),
            });
            hits.push(HitArea {
                id: WidgetId::UpdateStartup,
                rect: about_update_startup(shell),
            });
        }
        View::Activity => {
            hits.push(HitArea {
                id: WidgetId::HeaderPrimary,
                rect: header_primary(shell),
            });
        }
        View::Settings => {
            let (left, right) = settings_cards(shell);
            hits.push(HitArea {
                id: WidgetId::ToggleBackground,
                rect: settings_row(left, 0),
            });
            hits.push(HitArea {
                id: WidgetId::ToggleAuto,
                rect: settings_row(left, 1),
            });
            hits.push(HitArea {
                id: WidgetId::ToggleNotifications,
                rect: settings_row(left, 2),
            });
            hits.push(HitArea {
                id: WidgetId::ToggleStartup,
                rect: settings_row(right, 0),
            });
            hits.push(HitArea {
                id: WidgetId::DriveLetter,
                rect: settings_row(right, 1),
            });
            hits.push(HitArea {
                id: WidgetId::ToggleLanguage,
                rect: settings_control(right, 2, 84.0),
            });
        }
    }

    if state.hint.is_some() {
        hits.push(HitArea {
            id: WidgetId::InfoClose,
            rect: info_close(shell),
        });
    }

    if let Some(menu) = drive_menu_rect(shell, state) {
        let choices = state.drive_choices();
        let start = state
            .drive_scroll
            .min(choices.len().saturating_sub(DRIVE_MENU_VISIBLE_ROWS));
        for (slot, letter) in choices
            .iter()
            .skip(start)
            .take(DRIVE_MENU_VISIBLE_ROWS)
            .enumerate()
        {
            hits.push(HitArea {
                id: WidgetId::DriveOption(*letter),
                rect: drive_menu_item_rect(menu, slot),
            });
        }
    }

    if let Some(kind) = state.menu {
        if let Some(anchor) = hits
            .iter()
            .find(|hit| hit.id == anchor_id(kind))
            .map(|hit| hit.rect)
        {
            let menu = menu_rect(anchor, shell, kind);
            for index in 0..menu_entries(kind).len() {
                hits.push(HitArea {
                    id: WidgetId::MenuItem(index as u8),
                    rect: menu_item_rect(menu, index),
                });
            }
        }
    }

    hits
}

pub fn hit_test(hits: &[HitArea], x: f32, y: f32) -> Option<WidgetId> {
    hits.iter()
        .rev()
        .find(|hit| hit.rect.contains(x, y))
        .map(|hit| hit.id)
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::layout;
    use crate::ui::state::UiState;

    fn overlaps(a: Rect, b: Rect) -> bool {
        a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
    }

    #[test]
    fn hit_areas_fit_and_do_not_overlap() {
        for (width, height) in [(1024.0, 768.0), (819.0, 614.0), (768.0, 560.0)] {
            for info in [false, true] {
                let shell = layout::compute(width, height, info);
                let state = UiState::new();
                let hits = layout(&shell, &state);
                for hit in &hits {
                    assert!(
                        hit.rect.x >= 0.0 && hit.rect.y >= 0.0,
                        "{:?} at {:?} leaves the window",
                        hit.id,
                        hit.rect
                    );
                    assert!(
                        hit.rect.right() <= width + 0.5 && hit.rect.bottom() <= height + 0.5,
                        "{:?} at {:?} leaves {width}x{height}",
                        hit.id,
                        hit.rect
                    );
                }
                for left in 0..hits.len() {
                    for right in left + 1..hits.len() {
                        assert!(
                            !overlaps(hits[left].rect, hits[right].rect),
                            "{:?} overlaps {:?} at {width}x{height} info={info}",
                            hits[left].id,
                            hits[right].id
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn device_rows_and_sheet_fit() {
        let shell = layout::compute(819.0, 614.0, false);
        let device = crate::ui::state::Device {
            id: "d".into(),
            name: "Pixel 8".into(),
            model: "Pixel 8".into(),
            addr: "192.168.1.42".into(),
            port: 4242,
            drive: None,
            free: None,
        };
        let mut state = UiState::new();
        state.devices.push(device);
        let hits = layout(&shell, &state);
        for hit in &hits {
            assert!(
                hit.rect.right() <= 819.5 && hit.rect.bottom() <= 614.5,
                "{:?}",
                hit.id
            );
        }
        state.sheet = Some(0);
        let hits = layout(&shell, &state);
        for hit in &hits {
            assert!(
                hit.rect.right() <= 819.5 && hit.rect.bottom() <= 614.5,
                "{:?}",
                hit.id
            );
        }
        for left in 0..hits.len() {
            for right in left + 1..hits.len() {
                assert!(
                    !overlaps(hits[left].rect, hits[right].rect),
                    "{:?} overlaps {:?}",
                    hits[left].id,
                    hits[right].id
                );
            }
        }
    }

    #[test]
    fn settings_and_activity_hits_fit() {
        for (width, height) in [(1024.0, 768.0), (819.0, 614.0), (768.0, 560.0)] {
            let shell = layout::compute(width, height, false);
            for view in [
                crate::ui::state::View::Settings,
                crate::ui::state::View::Activity,
                crate::ui::state::View::About,
            ] {
                let state = UiState {
                    view,
                    ..UiState::new()
                };
                let hits = layout(&shell, &state);
                for hit in &hits {
                    assert!(hit.rect.right() <= width + 0.5, "{:?} leaves {width}", hit.id);
                    assert!(
                        hit.rect.bottom() <= height + 0.5,
                        "{:?} leaves {height}",
                        hit.id
                    );
                }
                for left in 0..hits.len() {
                    for right in left + 1..hits.len() {
                        assert!(
                            !overlaps(hits[left].rect, hits[right].rect),
                            "{:?} overlaps {:?} in {view:?} at {width}x{height}",
                            hits[left].id,
                            hits[right].id
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn settings_cards_fit_and_reflow() {
        let wide = layout::compute(1024.0, 768.0, false);
        let (left, right) = settings_cards(&wide);
        assert!(left.y == right.y);
        assert!(left.right() < right.x);
        assert_eq!(left.w, right.w);

        for size in [(819.0, 614.0), (768.0, 560.0)] {
            let folded = layout::compute(size.0, size.1, false);
            let (left, right) = settings_cards(&folded);
            assert!(left.y < right.y);
            assert_eq!(left.x, right.x);
            assert!(right.bottom() <= full_content(&folded).bottom());
        }
    }

    #[test]
    fn saved_card_matches_full_content_width() {
        for size in [(1024.0, 768.0), (819.0, 614.0), (768.0, 560.0)] {
            let shell = layout::compute(size.0, size.1, false);
            let card = saved_card(&shell);
            let content = full_content(&shell);
            assert_eq!(card.x, content.x);
            assert_eq!(card.w, content.w);
            assert_eq!(card.y, content.y);
            assert_eq!(card.h, content.h);
        }
    }

    #[test]
    fn about_sits_directly_above_settings_without_overlap() {
        for size in [(1024.0, 768.0), (819.0, 614.0), (768.0, 560.0)] {
            let shell = layout::compute(size.0, size.1, false);
            let about = nav_about(&shell);
            let settings = nav_footer(&shell);
            assert_eq!(about.x, settings.x);
            assert_eq!(about.w, settings.w);
            assert_eq!(about.y, settings.y - 48.0);
            assert!(about.bottom() < settings.y);
            for index in 0..3 {
                assert!(nav_cell(&shell, index).bottom() < about.y);
            }
        }
    }


}
