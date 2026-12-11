use crate::display::ScreenRect;
use crate::error::{PlatformError, Result};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// Actions emitted by system tray clicks and context menu items.
#[derive(Debug, Clone, PartialEq)]
pub enum TrayAction {
    ToggleDrawer { tray_bounds: Option<ScreenRect> },
    ToggleMonitoring,
    TogglePasteStack,
    SyncNow,
    OpenSettings,
    CheckUpdates,
    Quit,
}

/// Localized labels for building/updating the tray menu.
#[derive(Debug, Clone)]
pub struct TrayLabels {
    pub tooltip: String,
    pub show_window: String,
    pub pause_monitoring: String,
    pub resume_monitoring: String,
    pub paste_stack: String,
    pub sync_now: String,
    pub settings: String,
    pub check_updates: String,
    pub quit: String,
}

/// System tray handle wrapping `tray-icon` + `muda`.
pub struct TrayController {
    tray: TrayIcon,
    monitoring_item: MenuItem,
    pause_label: String,
    resume_label: String,
    paste_stack_item: CheckMenuItem,
    sync_now_item: MenuItem,
    id_show: MenuId,
    id_monitoring: MenuId,
    id_stack: MenuId,
    id_sync: MenuId,
    id_settings: MenuId,
    id_updates: MenuId,
    id_quit: MenuId,
}

impl TrayController {
    pub fn new(
        icon_png_bytes: &[u8],
        labels: &TrayLabels,
        paste_stack_enabled: bool,
        sync_enabled: bool,
        monitoring_paused: bool,
    ) -> Result<Self> {
        let icon = load_tray_icon(icon_png_bytes)?;

        let show_item = MenuItem::new(&labels.show_window, true, None);
        let monitoring_label = if monitoring_paused {
            &labels.resume_monitoring
        } else {
            &labels.pause_monitoring
        };
        let monitoring_item = MenuItem::new(monitoring_label, true, None);
        let paste_stack_item =
            CheckMenuItem::new(&labels.paste_stack, true, paste_stack_enabled, None);
        let sync_now_item = MenuItem::new(&labels.sync_now, sync_enabled, None);
        let settings_item = MenuItem::new(&labels.settings, true, None);
        let updates_item = MenuItem::new(&labels.check_updates, true, None);
        let quit_item = MenuItem::new(&labels.quit, true, None);

        let id_show = show_item.id().clone();
        let id_monitoring = monitoring_item.id().clone();
        let id_stack = paste_stack_item.id().clone();
        let id_sync = sync_now_item.id().clone();
        let id_settings = settings_item.id().clone();
        let id_updates = updates_item.id().clone();
        let id_quit = quit_item.id().clone();

        let menu = Menu::new();
        menu.append(&show_item)
            .map_err(|e| PlatformError::Tray(e.to_string()))?;
        menu.append(&monitoring_item)
            .map_err(|e| PlatformError::Tray(e.to_string()))?;
        menu.append(&paste_stack_item)
            .map_err(|e| PlatformError::Tray(e.to_string()))?;
        menu.append(&sync_now_item)
            .map_err(|e| PlatformError::Tray(e.to_string()))?;
        menu.append(&settings_item)
            .map_err(|e| PlatformError::Tray(e.to_string()))?;
        menu.append(&updates_item)
            .map_err(|e| PlatformError::Tray(e.to_string()))?;
        menu.append(&PredefinedMenuItem::separator())
            .map_err(|e| PlatformError::Tray(e.to_string()))?;
        menu.append(&quit_item)
            .map_err(|e| PlatformError::Tray(e.to_string()))?;

        let tray = TrayIconBuilder::new()
            .with_icon(icon)
            .with_tooltip(&labels.tooltip)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()
            .map_err(|e| PlatformError::Tray(e.to_string()))?;

        Ok(Self {
            tray,
            monitoring_item,
            pause_label: labels.pause_monitoring.clone(),
            resume_label: labels.resume_monitoring.clone(),
            paste_stack_item,
            sync_now_item,
            id_show,
            id_monitoring,
            id_stack,
            id_sync,
            id_settings,
            id_updates,
            id_quit,
        })
    }

    pub fn set_monitoring_paused(&self, paused: bool) {
        self.monitoring_item.set_text(if paused {
            &self.resume_label
        } else {
            &self.pause_label
        });
    }

    pub fn set_paste_stack_checked(&self, checked: bool) {
        self.paste_stack_item.set_checked(checked);
    }

    pub fn set_sync_enabled(&self, enabled: bool) {
        self.sync_now_item.set_enabled(enabled);
    }

    pub fn tray_icon(&self) -> &TrayIcon {
        &self.tray
    }

    /// Non-blocking drain of pending tray click and menu events.
    pub fn poll_actions(&self) -> Vec<TrayAction> {
        let mut actions = Vec::new();

        while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                rect,
                ..
            } = ev
            {
                let bounds = ScreenRect {
                    x: rect.position.x as f32,
                    y: rect.position.y as f32,
                    width: rect.size.width as f32,
                    height: rect.size.height as f32,
                };
                actions.push(TrayAction::ToggleDrawer {
                    tray_bounds: Some(bounds),
                });
            }
        }

        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            if ev.id == self.id_show {
                actions.push(TrayAction::ToggleDrawer { tray_bounds: None });
            } else if ev.id == self.id_monitoring {
                actions.push(TrayAction::ToggleMonitoring);
            } else if ev.id == self.id_stack {
                actions.push(TrayAction::TogglePasteStack);
            } else if ev.id == self.id_sync {
                actions.push(TrayAction::SyncNow);
            } else if ev.id == self.id_settings {
                actions.push(TrayAction::OpenSettings);
            } else if ev.id == self.id_updates {
                actions.push(TrayAction::CheckUpdates);
            } else if ev.id == self.id_quit {
                actions.push(TrayAction::Quit);
            }
        }

        actions
    }
}

fn load_tray_icon(png_bytes: &[u8]) -> Result<Icon> {
    let img = image::load_from_memory(png_bytes)
        .map_err(|e| PlatformError::Tray(format!("invalid tray icon image: {e}")))?;
    let resized = img.thumbnail(32, 32).to_rgba8();
    let (w, h) = resized.dimensions();
    Icon::from_rgba(resized.into_raw(), w, h).map_err(|e| PlatformError::Tray(e.to_string()))
}
