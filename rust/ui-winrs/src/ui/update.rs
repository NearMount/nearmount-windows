//! State for update checks, the update prompt and the status snackbar.

use crate::updater::UpdateInfo;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateTone {
    Info,
    Success,
    Error,
}

#[derive(Clone, Debug)]
pub struct UpdateStatus {
    pub message: String,
    pub tone: UpdateTone,
}

#[derive(Clone, Debug)]
pub struct UpdatePrompt {
    pub info: UpdateInfo,
    pub offer_skip: bool,
    pub downloading: bool,
    pub progress: f64,
    pub error: Option<String>,
}

impl UpdatePrompt {
    pub fn percent(&self) -> u32 {
        (self.progress.clamp(0.0, 1.0) * 100.0).round() as u32
    }
}

#[derive(Clone, Debug)]
pub struct UpdateState {
    pub checking: bool,
    pub skip_startup: bool,
    pub prompt: Option<UpdatePrompt>,
    pub status: Option<UpdateStatus>,
}

impl Default for UpdateState {
    fn default() -> Self {
        Self {
            checking: false,
            skip_startup: false,
            prompt: None,
            status: None,
        }
    }
}

impl UpdateState {
    pub fn show_status(&mut self, tone: UpdateTone, message: impl Into<String>) {
        self.status = Some(UpdateStatus {
            message: message.into(),
            tone,
        });
    }
}
