//! The views inside the popup that draw themselves again on their own.

use std::rc::Rc;

use gpui::{AppContext as _, Context, Entity, WeakEntity, Window};
use owncord_viewmodel::ViewModels;

use super::DirectDock;
use crate::ChatActions;
use crate::views::call_panel::{CallPanel, CallPlace};
use crate::views::dm_waiting::WaitingNotice;
use crate::views::message_box::MessageBox;
use crate::views::messages::{TypingLine, TypingPane};
use crate::views::shell::ServerShell;
use crate::views::upload_tray::{Pane, UploadTray};

pub(super) fn popup_parts(
    models: &Entity<ViewModels>,
    chat: &Rc<dyn ChatActions>,
    shell: &WeakEntity<ServerShell>,
    message_box: &Entity<MessageBox>,
    window: &mut Window,
    cx: &mut Context<DirectDock>,
) -> (
    Entity<TypingLine>,
    Entity<WaitingNotice>,
    Entity<CallPanel>,
    Entity<UploadTray>,
) {
    let typing = {
        let models = models.clone();
        cx.new(|cx| TypingLine::new(models, TypingPane::Dm, cx))
    };
    let waiting_notice = {
        let models = models.clone();
        cx.new(|cx| WaitingNotice::new(models, CallPlace::Popup, cx))
    };
    let call = {
        let (models, chat, shell) = (models.clone(), Rc::clone(chat), shell.clone());
        cx.new(|cx| CallPanel::new(models, chat, shell, CallPlace::Popup, cx))
    };
    let tray = {
        let (models, message_box) = (models.clone(), message_box.clone());
        let shell = shell.clone();
        cx.new(|cx| UploadTray::new(models, &message_box, shell, Pane::Dm, window, cx))
    };
    (typing, waiting_notice, call, tray)
}
