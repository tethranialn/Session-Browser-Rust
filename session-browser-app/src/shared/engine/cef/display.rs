use super::handler::SessionHandler;
use cef::*;
use std::sync::{Arc, Mutex, Weak};
use crate::shared::sessions::SessionContext;
use url::Url;
use crate::shared::application::WindowTabState;

wrap_display_handler! {
    pub(super) struct SessionDisplayHandler {
        inner: Arc<Mutex<SessionHandler>>,
        tab_id: String,
        tab_state: Weak<Mutex<Option<WindowTabState>>>,
        session_context: Arc<Mutex<Option<SessionContext>>>,
    }

    impl DisplayHandler {
        fn on_address_change(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            url: Option<&CefString>,
        ) {
            let mut browser = browser;
            let mut inner = self.inner.lock().expect("Failed to lock inner");
            inner.on_address_change(browser.as_deref_mut(), frame, url, &self.tab_id);
        }

        fn on_title_change(&self, browser: Option<&mut Browser>, title: Option<&CefString>) {
            let mut browser = browser;
            let title_text = title.map(ToString::to_string);
            {
                let mut inner = self.inner.lock().expect("Failed to lock inner");
                inner.on_title_change(browser.as_deref_mut(), title, &self.tab_id);
            }
            if let (Some(cell), Some(title)) = (self.tab_state.upgrade(), title_text) {
                if let Ok(mut slot) = cell.lock() {
                    if let Some(state) = slot.as_mut() {
                        state.on_title_changed(&self.tab_id, &title);
                    }
                }
            }
            maybe_show_password_save_prompt(
                browser,
                &self.session_context,
                &self.tab_id,
            );
        }
    }
}


fn maybe_show_password_save_prompt(
    browser: Option<&mut Browser>,
    session_context: &Arc<Mutex<Option<SessionContext>>>,
    tab_id: &str,
) {
    let Some(browser) = browser else { return; };
    let Some(mut frame) = browser.main_frame() else { return; };
    let page_url = CefString::from(&frame.url()).to_string();
    let Ok(parsed) = Url::parse(&page_url) else { return; };
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return;
    }
    let origin = parsed.origin().ascii_serialization();
    let prompt = session_context.lock().ok().and_then(|guard| {
        guard.as_ref().and_then(|context| {
            if context.is_anonymous_tab(tab_id)
                || !context.settings().password_save_prompt_enabled
            {
                return None;
            }
            context.password_vault().pending_password_candidate_prompt(tab_id, &origin)
        })
    });
    let Some((token, username)) = prompt else { return; };
    let token = serde_json::to_string(&token).unwrap_or_else(|_| "\"\"".to_owned());
    let username = serde_json::to_string(&username)
        .unwrap_or_else(|_| "\"\"".to_owned())
        .replace("</", "<\\/");
    let origin = serde_json::to_string(&origin)
        .unwrap_or_else(|_| "\"\"".to_owned())
        .replace("</", "<\\/");
    let script = format!(r#"
(() => {{
  if (document.getElementById("__session_browser_password_prompt_host")) return;
  const token = {token};
  const host = document.createElement("div");
  host.id = "__session_browser_password_prompt_host";
  const shadow = host.attachShadow({{mode:"closed"}});
  const style = document.createElement("style");
  style.textContent = ".card{{box-sizing:border-box;width:min(360px,calc(100vw - 36px));padding:16px;border:1px solid #596782;border-radius:13px;background:#171d29;color:#f3f5fa;box-shadow:0 8px 36px #0009;font:14px Segoe UI,sans-serif}}.card strong{{display:block;font-size:15px;margin-bottom:7px}}.card p{{margin:0 0 12px;color:#c4cad8;line-height:1.45;overflow-wrap:anywhere}}.actions{{display:flex;gap:8px}}.actions a{{display:inline-block;padding:8px 11px;border-radius:7px;text-decoration:none;color:#fff;background:#34466f;border:1px solid #596b9b}}.actions a.dismiss{{background:#252b38;border-color:#4b5260}}";
  const card = document.createElement("section");
  card.className = "card";
  const heading = document.createElement("strong");
  heading.textContent = "Сохранить пароль?";
  const description = document.createElement("p");
  description.textContent = "Сохранить учётные данные для " + {origin} + " под именем " + {username} + "?";
  const actions = document.createElement("div");
  actions.className = "actions";
  const save = document.createElement("a");
  save.textContent = "Сохранить";
  save.href = "https://session-browser.invalid/vault/candidate/" + token + "/save";
  const dismiss = document.createElement("a");
  dismiss.className = "dismiss";
  dismiss.textContent = "Не сейчас";
  dismiss.href = "https://session-browser.invalid/vault/candidate/" + token + "/dismiss";
  actions.append(save, dismiss);
  card.append(heading, description, actions);
  shadow.append(style, card);
  (document.body || document.documentElement).append(host);
}})();
"#);
    let script = CefString::from(script.as_str());
    let source = CefString::from("https://session-browser.invalid/password-save-prompt");
    frame.execute_java_script(Some(&script), Some(&source), 0);
}
