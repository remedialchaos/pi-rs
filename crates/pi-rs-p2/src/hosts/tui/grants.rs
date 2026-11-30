//! The local key listener grants one clipboard write for the currently displayed answer,
//! and handles `app.clipboard.pasteImage` (attaching clipboard images before falling back to text paste).
//! Executing synchronously keeps a grant from surviving navigation or terminal shutdown.
use super::clipboard::{ClipboardImage, read_clipboard_image, read_clipboard_text};
use base64::{Engine, engine::general_purpose::STANDARD};
use pi_rs_p2_tui::{KeyPlatform, builtin_keybindings, resolve_privileged_keys};
use pi_rs_tui::{Component, Editor, keys::matches_key_data};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Default)]
pub(super) struct CopyGrant {
    answer: String,
    pending: Option<String>,
    pending_image: Option<Result<ClipboardImage, String>>,
}
impl CopyGrant {
    pub(super) fn display(&mut self, answer: &str) {
        self.answer = answer.to_owned();
        self.pending = None;
    }
    pub(super) fn take(&mut self) -> Option<String> {
        self.pending.take()
    }
    pub(super) fn take_image(&mut self) -> Option<Result<ClipboardImage, String>> {
        self.pending_image.take()
    }
    pub(super) fn handle_paste_with(
        &mut self,
        editor: &mut Editor,
        read_image: impl FnOnce() -> Result<Option<ClipboardImage>, String>,
        read_text: impl FnOnce() -> Option<String>,
    ) {
        match read_image() {
            Ok(Some(image)) => {
                self.pending_image = Some(Ok(image));
            }
            Err(err) => {
                self.pending_image = Some(Err(err));
            }
            Ok(None) => {
                if let Some(text) = read_text() {
                    let clean: String = text
                        .chars()
                        .filter(|c| !c.is_control() || matches!(c, '\t' | '\n'))
                        .collect();
                    if !clean.is_empty() {
                        editor.handle_input(&format!("\x1b[200~{clean}\x1b[201~"));
                    }
                }
            }
        }
    }
    pub(super) fn listener(
        state: Rc<RefCell<Self>>,
        user: &pi_rs_p2_tui::KeybindingsConfig,
        editor: Rc<RefCell<Editor>>,
        platform: KeyPlatform,
    ) -> impl FnMut(&str) -> bool + use<> {
        let bindings = builtin_keybindings(platform);
        let mut resolved = resolve_privileged_keys(&bindings, user);
        let keys = resolved
            .keys
            .shift_remove("app.message.copy")
            .unwrap_or_default();
        let paste = resolved
            .keys
            .shift_remove("app.clipboard.pasteImage")
            .unwrap_or_default();
        move |input| {
            if pi_rs_tui::keys::is_key_release_data(input) {
                return false;
            }
            if paste.iter().any(|key| matches_key_data(input, key)) {
                state.borrow_mut().handle_paste_with(
                    &mut editor.borrow_mut(),
                    read_clipboard_image,
                    read_clipboard_text,
                );
                return true;
            }
            if !keys.iter().any(|key| matches_key_data(input, key)) {
                return false;
            }
            let mut grant = state.borrow_mut();
            if !grant.answer.is_empty() && grant.answer.len() <= 75_000 {
                grant.pending = Some(format!(
                    "\x1b]52;c;{}\x1b\\",
                    STANDARD.encode(grant.answer.as_bytes())
                ));
            }
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pi_rs_p2_tui::{Theme, ThemeRef};
    use pi_rs_tui::{EditorComponent, EditorOptions};

    fn test_editor() -> Editor {
        let theme = ThemeRef::new(Theme::default());
        Editor::new(
            Box::new(|| 24),
            Rc::new(|| {}),
            theme.editor(),
            EditorOptions::default(),
        )
    }

    #[test]
    fn paste_image_stages_image_and_skips_text_fallback() {
        let mut grant = CopyGrant::default();
        let mut editor = test_editor();
        let png = vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3];
        let mut text_called = false;
        grant.handle_paste_with(
            &mut editor,
            || {
                Ok(Some(ClipboardImage {
                    bytes: png.clone(),
                    mime_type: "image/png".into(),
                }))
            },
            || {
                text_called = true;
                Some("should not paste".into())
            },
        );
        assert!(!text_called, "text fallback must not run when image exists");
        assert!(editor.text().is_empty());
        let staged = grant.take_image();
        assert_eq!(
            staged,
            Some(Ok(ClipboardImage {
                bytes: png,
                mime_type: "image/png".into(),
            }))
        );
    }

    #[test]
    fn paste_falls_back_to_text_only_when_no_image_is_present() {
        let mut grant = CopyGrant::default();
        let mut editor = test_editor();
        grant.handle_paste_with(
            &mut editor,
            || Ok(None),
            || Some("hello\x00world\t!".into()),
        );
        assert!(grant.take_image().is_none());
        assert_eq!(editor.text(), "helloworld    !");
    }

    #[test]
    fn paste_surfaces_clipboard_image_read_errors_without_falling_back() {
        let mut grant = CopyGrant::default();
        let mut editor = test_editor();
        grant.handle_paste_with(
            &mut editor,
            || Err("Failed to read image bytes from Wayland clipboard".into()),
            || Some("fallback".into()),
        );
        assert!(editor.text().is_empty());
        assert_eq!(
            grant.take_image(),
            Some(Err(
                "Failed to read image bytes from Wayland clipboard".into()
            ))
        );
    }
}
