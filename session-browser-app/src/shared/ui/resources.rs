use cef::*;
use crate::shared::storage::PasswordVaultStatus;
use session_browser_core::data::PasswordVaultEntrySummary;
use session_browser_core::{
    accounts::AccountStore,
    core::settings::{BrowserSettings, Theme},
    data::{Account, Bookmark, DownloadRecord, DownloadStatus, HistoryEntry},
    library::BrowserLibrary,
    permissions::{PermissionDecision, PermissionDefault, PermissionName},
    tabs::{GroupKind, WorkspaceGroup},
    core::settings::SearchProvider,
};

const MAX_START_PAGE_BOOKMARKS: usize = 12;
const MAX_START_PAGE_HISTORY: usize = 8;

/// Build a browser-owned offline start page with the current profile library.
/// Anonymous tabs can see bookmarks but never receive regular browsing history.
pub fn start_page_url(library: &BrowserLibrary, show_history: bool) -> String {
    start_page_url_with_provider(library, show_history, SearchProvider::Google)
}

/// Compatibility wrapper for callers that only need to choose a search provider.
pub fn start_page_url_with_provider(
    library: &BrowserLibrary,
    show_history: bool,
    search_provider: SearchProvider,
) -> String {
    let mut settings = BrowserSettings::default();
    settings.search_provider = search_provider;
    start_page_url_with_settings(library, show_history, &settings)
}

/// Build the bundled start page from the persisted browser settings.
pub fn start_page_url_with_settings(
    library: &BrowserLibrary,
    show_history: bool,
    settings: &BrowserSettings,
) -> String {
    let html = start_page_html(library, show_history, settings);
    let encoded = CefString::from(&base64_encode(Some(html.as_bytes())));
    let encoded = CefString::from(&uriencode(Some(&encoded), 0)).to_string();
    format!("data:text/html;base64,{encoded}")
}

/// Build a browser-owned download library page. Anonymous sessions deliberately
/// receive an empty view rather than metadata belonging to the regular profile.
pub fn downloads_page_url(downloads: &[DownloadRecord], show_downloads: bool) -> String {
    let html = downloads_page_html(downloads, show_downloads);
    let encoded = CefString::from(&base64_encode(Some(html.as_bytes())));
    let encoded = CefString::from(&uriencode(Some(&encoded), 0)).to_string();
    format!("data:text/html;base64,{encoded}")
}

/// Build a safe, browser-owned history page. Private sessions receive no
/// regular-profile history records.
pub fn history_page_url(history: &[HistoryEntry], show_history: bool) -> String {
    let html = history_page_html(history, show_history);
    let encoded = CefString::from(&base64_encode(Some(html.as_bytes())));
    let encoded = CefString::from(&uriencode(Some(&encoded), 0)).to_string();
    format!("data:text/html;base64,{encoded}")
}

/// Build a full bookmarks manager from the validated application library.
pub fn bookmarks_page_url(bookmarks: &[Bookmark], can_edit: bool) -> String {
    let html = bookmarks_page_html(bookmarks, can_edit);
    let encoded = CefString::from(&base64_encode(Some(html.as_bytes())));
    let encoded = CefString::from(&uriencode(Some(&encoded), 0)).to_string();
    format!("data:text/html;base64,{encoded}")
}

/// Build the password-vault manager. Password values are never rendered into
/// this page; credential mutations are submitted only via POST form bodies.
pub fn password_vault_page_url(
    status: Option<&PasswordVaultStatus>,
    entries: &[PasswordVaultEntrySummary],
    notice: Option<&str>,
) -> String {
    let html = password_vault_page_html(status, entries, notice);
    let encoded = CefString::from(&base64_encode(Some(html.as_bytes())));
    let encoded = CefString::from(&uriencode(Some(&encoded), 0)).to_string();
    format!("data:text/html;base64,{encoded}")
}

fn password_vault_page_html(
    status: Option<&PasswordVaultStatus>,
    entries: &[PasswordVaultEntrySummary],
    notice: Option<&str>,
) -> String {
    let notice = notice
        .map(|message| format!("<p class=\"notice\">{}</p>", escape_html(message)))
        .unwrap_or_default();

    let content = match status {
        None => "<section class=\"card\"><h2>Недоступно в анонимном режиме</h2><p>Хранилище паролей доступно только в обычном профиле.</p></section>".to_owned(),
        Some(status) if !status.configured => r#"
<section class="card">
  <h2>Создать хранилище</h2>
  <p>Придумайте мастер-пароль длиной не менее 10 символов. Он не сохраняется в открытом виде.</p>
  <form method="post" action="https://session-browser.invalid/vault/setup">
    <label>Мастер-пароль<input type="password" name="master_password" minlength="10" maxlength="1024" autocomplete="new-password" required></label>
    <label>Повторите пароль<input type="password" name="confirm_password" minlength="10" maxlength="1024" autocomplete="new-password" required></label>
    <button type="submit">Создать защищённое хранилище</button>
  </form>
</section>"#.to_owned(),
        Some(status) if !status.unlocked => r#"
<section class="card">
  <h2>Разблокировать хранилище</h2>
  <p>Секреты остаются зашифрованными, пока хранилище заблокировано.</p>
  <form method="post" action="https://session-browser.invalid/vault/unlock">
    <label>Мастер-пароль<input type="password" name="master_password" maxlength="1024" autocomplete="current-password" required></label>
    <button type="submit">Разблокировать</button>
  </form>
</section>"#.to_owned(),
        Some(status) => {
            let rows = if entries.is_empty() {
                "<p class=\"empty\">Сохранённых учётных данных пока нет.</p>".to_owned()
            } else {
                entries.iter().map(|entry| {
                    let id = escape_html(&entry.id);
                    format!(
                        r#"<article class="entry" data-search="{}"><div><strong>{}</strong><small>{}</small><span>{}</span></div><div class="entry-actions"><form method="post" action="https://session-browser.invalid/vault/copy"><input type="hidden" name="id" value="{}"><button type="submit">Скопировать пароль</button></form><form method="post" action="https://session-browser.invalid/vault/delete"><input type="hidden" name="id" value="{}"><button class="danger" type="submit">Удалить</button></form></div></article>"#,
                        escape_html(&format!("{} {} {}", entry.title, entry.origin, entry.username)),
                        escape_html(&entry.title),
                        escape_html(&entry.origin),
                        escape_html(&entry.username),
                        id,
                        id,
                    )
                }).collect::<String>()
            };
            format!(r#"
<section class="card status"><div><h2>Хранилище разблокировано</h2><p>{} записей · автоблокировка через {} минут бездействия</p></div><form method="post" action="https://session-browser.invalid/vault/lock"><input type="hidden" name="confirm" value="lock"><button type="submit">Заблокировать</button></form></section>
<section class="card"><h2>Сохранённые пароли</h2><label>Поиск по сайту или логину<input id="vault-filter" type="search" placeholder="example.com или alice" autocomplete="off"></label>{rows}</section>
<section class="card">
  <h2>Добавить или обновить учётные данные</h2>
  <p>Запись с тем же сайтом и логином обновится. Пароль не появится в списке.</p>
  <form method="post" action="https://session-browser.invalid/vault/save">
    <input type="hidden" name="id" value="">
    <label>Сайт<input type="text" name="origin" placeholder="https://example.com" maxlength="2048" required></label>
    <label>Название<input type="text" name="title" maxlength="120" placeholder="Рабочая учётная запись"></label>
    <label>Логин<input type="text" name="username" maxlength="254" autocomplete="off" required></label>
    <label>Пароль<input id="vault-password" type="password" name="password" maxlength="4096" autocomplete="new-password" required></label>
    <div class="vault-password-tools"><button id="vault-generate-password" type="button">Сгенерировать надёжный пароль</button><button id="vault-toggle-password" type="button" aria-pressed="false">Показать пароль</button></div>
    <button type="submit">Сохранить пароль</button>
  </form>
</section>
<section class="card">
  <h2>Импорт из CSV</h2>
  <p>Поддерживаются экспорты Chromium/Chrome и Firefox с колонками URL, Username и Password.</p>
  <form method="post" action="https://session-browser.invalid/vault/import">
    <label>CSV-файл (до 20 МиБ)<textarea name="csv" rows="8" spellcheck="false" required></textarea></label>
    <button type="submit">Импортировать</button>
  </form>
</section>
<section class="card">
  <h2>Сменить мастер-пароль</h2>
  <form method="post" action="https://session-browser.invalid/vault/change-master-password">
    <label>Новый мастер-пароль<input type="password" name="new_master_password" minlength="10" maxlength="1024" autocomplete="new-password" required></label>
    <label>Повторите пароль<input type="password" name="confirm_password" minlength="10" maxlength="1024" autocomplete="new-password" required></label>
    <button type="submit">Изменить мастер-пароль</button>
  </form>
</section>"#,
                status.count.unwrap_or(entries.len()),
                status.auto_lock_minutes,
            )
        }
    };

    format!(r#"<!doctype html>
<html lang="ru"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Хранилище паролей — {{session::browser}} [R]</title>
<style>
:root{{color-scheme:dark;font-family:Segoe UI,sans-serif;background:#11131a;color:#eef0f7}}
*{{box-sizing:border-box}}body{{max-width:920px;margin:42px auto;padding:0 22px}}
h1{{font-size:30px;margin:0 0 8px}}h2{{font-size:18px;margin:0 0 12px}}
.subtitle{{color:#a7adbf;margin:0 0 24px}}.card{{padding:20px;margin:14px 0;border:1px solid #343949;border-radius:13px;background:#1b1f2a}}
.notice{{padding:12px 14px;border:1px solid #8a6b35;border-radius:9px;background:#332a1b;color:#ffe0a2}}
form{{display:grid;gap:12px}}label{{display:grid;gap:6px;color:#c5cada;font-size:13px}}
input,textarea{{width:100%;padding:10px 12px;border:1px solid #4a5368;border-radius:8px;background:#111722;color:#fff;font:inherit}}
textarea{{resize:vertical;font-family:Consolas,monospace;font-size:12px}}
button{{justify-self:start;border:1px solid #596b9b;border-radius:8px;padding:9px 14px;background:#34466f;color:#fff;cursor:pointer;font:inherit}}
button:hover{{background:#405887}}button.danger{{border-color:#76515a;background:#462b33}}
.entry{{display:flex;justify-content:space-between;align-items:center;gap:18px;padding:13px 0;border-bottom:1px solid #343949}}
.entry:last-child{{border-bottom:0}}.entry > div:not(.entry-actions){{display:grid;gap:4px;min-width:0}}.entry strong{{overflow-wrap:anywhere}}
.entry small,.entry span{{color:#a7adbf;overflow-wrap:anywhere}}.entry-actions{{display:flex;gap:8px;align-items:center}}.vault-password-tools{{display:flex;gap:8px;flex-wrap:wrap}}.entry[hidden]{{display:none}}.entry-actions form{{display:block;flex:0 0 auto}}
.status{{display:flex;justify-content:space-between;align-items:center;gap:18px}}.status p{{color:#a7adbf;margin:0}}
.empty{{padding:16px;background:#131722;border-radius:8px;color:#a7adbf}}
@media(max-width:600px){{body{{margin:24px auto}}.status,.entry{{align-items:stretch;flex-direction:column}}.entry-actions{{flex-direction:column;align-items:stretch}}.entry-actions form button{{width:100%}}}}
</style></head>
<body><h1>Хранилище паролей</h1><p class="subtitle">AES-256-GCM · мастер-пароль не хранится · блокировка через 10 минут · очистка скопированного пароля через 30 секунд</p>
{notice}{content}
<script>
(() => {{
  const input = document.getElementById("vault-password");
  const generate = document.getElementById("vault-generate-password");
  const toggle = document.getElementById("vault-toggle-password");
  const filter = document.getElementById("vault-filter");

  if (generate && input) {{
    generate.addEventListener("click", () => {{
      const alphabet = "ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789!@#$%_-+=";
      const limit = Math.floor(256 / alphabet.length) * alphabet.length;
      let output = "";
      while (output.length < 24) {{
        const bytes = new Uint8Array(32);
        crypto.getRandomValues(bytes);
        for (const byte of bytes) {{
          if (byte < limit) output += alphabet[byte % alphabet.length];
          if (output.length === 24) break;
        }}
      }}
      input.value = output;
      input.dispatchEvent(new Event("input", {{ bubbles: true }}));
      input.focus();
    }});
  }}

  if (toggle && input) {{
    toggle.addEventListener("click", () => {{
      const visible = input.type === "password";
      input.type = visible ? "text" : "password";
      toggle.textContent = visible ? "Скрыть пароль" : "Показать пароль";
      toggle.setAttribute("aria-pressed", String(visible));
    }});
  }}

  if (filter) {{
    filter.addEventListener("input", () => {{
      const query = filter.value.trim().toLocaleLowerCase();
      document.querySelectorAll(".entry[data-search]").forEach(entry => {{
        entry.hidden = !entry.dataset.search.toLocaleLowerCase().includes(query);
      }});
    }});
  }}
}})();
</script>
</body></html>"#)
}

/// Build the browser settings page from the validated persistent settings.
pub fn settings_page_url(settings: &BrowserSettings) -> String {
    let html = settings_page_html(settings);
    let encoded = CefString::from(&base64_encode(Some(html.as_bytes())));
    let encoded = CefString::from(&uriencode(Some(&encoded), 0)).to_string();
    format!("data:text/html;base64,{encoded}")
}

/// Build the site permission manager for one canonical HTTP(S) origin.
pub fn site_permissions_page_url(
    origin: &str,
    permissions: &[(PermissionName, Option<PermissionDecision>)],
    inherited_defaults: &[(PermissionName, PermissionDefault)],
    can_edit: bool,
) -> String {
    let html = site_permissions_page_html(origin, permissions, inherited_defaults, can_edit);
    let encoded = CefString::from(&base64_encode(Some(html.as_bytes())));
    let encoded = CefString::from(&uriencode(Some(&encoded), 0)).to_string();
    format!("data:text/html;base64,{encoded}")
}

fn site_permissions_page_html(
    origin: &str,
    permissions: &[(PermissionName, Option<PermissionDecision>)],
    inherited_defaults: &[(PermissionName, PermissionDefault)],
    can_edit: bool,
) -> String {
    let origin_hex = origin
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let rows = crate::shared::sessions::context::SITE_PERMISSION_NAMES
        .iter()
        .map(|permission| {
            // Private pages must not reveal site decisions or inherited rules,
            // even if a future caller accidentally passes regular-profile data.
            let decision = if can_edit {
                permissions
                    .iter()
                    .find(|(name, _)| name == permission)
                    .and_then(|(_, decision)| *decision)
            } else {
                None
            };
            let inherited = if can_edit {
                inherited_defaults
                    .iter()
                    .find(|(name, _)| name == permission)
                    .map(|(_, value)| *value)
                    .unwrap_or(PermissionDefault::Ask)
            } else {
                PermissionDefault::Ask
            };
            let status = match decision {
                Some(PermissionDecision::Allow) => "Разрешено (правило сайта)",
                Some(PermissionDecision::Deny) => "Запрещено (правило сайта)",
                None => match inherited {
                    PermissionDefault::Allow => "Разрешено по правилу группы/браузера",
                    PermissionDefault::Deny => "Запрещено по правилу группы/браузера",
                    PermissionDefault::Ask => "Ask: запросы пока запрещены",
                },
            };
            let actions = if can_edit {
                format!(
                    r#"<nav class="actions">
<a href="https://session-browser.invalid/permissions/set/{}/allow/{origin_hex}">Разрешить</a>
<a href="https://session-browser.invalid/permissions/set/{}/deny/{origin_hex}">Запретить</a>
<a href="https://session-browser.invalid/permissions/reset/{}/{origin_hex}">Сбросить</a>
</nav>"#,
                    permission.slug(),
                    permission.slug(),
                    permission.slug(),
                )
            } else {
                String::new()
            };
            format!(
                r#"<article class="row"><strong>{}</strong><small>{status}</small>{actions}</article>"#,
                escape_html(permission.label()),
            )
        })
        .collect::<String>();
    let note = if can_edit {
        "Правило сайта имеет приоритет. Если его нет, действует правило группы, затем общая настройка браузера. Ask пока безопасно запрещает запрос до подключения интерактивного системного диалога."
    } else {
        "В анонимной вкладке правила обычного профиля не показываются и не изменяются; запросы разрешений запрещены."
    };
    library_page_html(
        "Разрешения сайта",
        &format!(
            r#"<p class="subtitle">Сайт: <strong>{}</strong></p><p class="note">{note}</p>{rows}"#,
            escape_html(origin),
        ),
    )
}

/// Build the workspace group manager.
pub fn groups_page_url(groups: &[WorkspaceGroup], can_edit: bool) -> String {
    let html = groups_page_html(groups, can_edit);
    let encoded = CefString::from(&base64_encode(Some(html.as_bytes())));
    let encoded = CefString::from(&uriencode(Some(&encoded), 0)).to_string();
    format!("data:text/html;base64,{encoded}")
}

fn groups_page_html(groups: &[WorkspaceGroup], can_edit: bool) -> String {
    let create_form = if can_edit {
        r#"<form class="create-form" action="https://session-browser.invalid/groups/create" method="get">
<h2>Создать группу</h2>
<label>Название<input name="name" maxlength="64" required placeholder="Например, Работа"></label>
<label>Тип<select name="kind"><option value="normal">Обычная</option><option value="isolated">Изолированная</option></select></label>
<label>Домен для изоляции<input name="domain" maxlength="253" placeholder="chat.example"></label>
<button type="submit">Создать</button>
</form>
<p class="note">Обычные группы используют основной профиль. В изолированной группе каждая вкладка получает отдельный Chromium-профиль с ограничением по домену.</p>"#
    } else {
        ""
    };
    let rows = if !can_edit {
        r#"<p class="empty">Список групп скрыт в анонимной вкладке.</p>"#.to_owned()
    } else if groups.is_empty() {
        r#"<p class="empty">Групп пока нет.</p>"#.to_owned()
    } else {
        groups.iter().map(|group| render_group(group, true)).collect::<String>()
    };
    library_page_html("Группы и сессии", &format!("{create_form}{rows}"))
}

fn render_group(group: &WorkspaceGroup, can_edit: bool) -> String {
    let id = escape_html(&group.id);
    let color = escape_html(group.color.as_deref().unwrap_or("#69748d"));
    let kind = match group.kind {
        GroupKind::NormalBrowser => "Обычная группа",
        GroupKind::Isolated => "Изолированная группа",
    };
    let domain = escape_html(group.domain.as_deref().unwrap_or("Общий профиль"));
    // Never reveal anonymous-tab titles or URLs in the regular workspace manager.
    let visible_tabs = group
        .tabs
        .iter()
        .filter(|tab| !tab.identity.anonymous)
        .collect::<Vec<_>>();
    let tabs = if visible_tabs.is_empty() {
        r#"<p class="empty">Вкладок нет. Откройте группу, чтобы создать первую.</p>"#.to_owned()
    } else {
        visible_tabs.iter().map(|tab| format!(
            r#"<div class="group-tab"><strong>{}</strong><small>{}</small></div>"#,
            escape_html(&tab.title),
            escape_html(tab.url.as_deref().unwrap_or("Новая вкладка")),
        )).collect::<String>()
    };
    let permission_defaults = if can_edit {
        crate::shared::sessions::context::SITE_PERMISSION_NAMES
            .iter()
            .map(|permission| {
                let current = group.permission_defaults.get(permission)
                    .copied()
                    .unwrap_or(PermissionDefault::Ask);
                let options = [
                    PermissionDefault::Ask,
                    PermissionDefault::Allow,
                    PermissionDefault::Deny,
                ]
                .iter()
                .map(|value| {
                    let active = if current == *value { " active" } else { "" };
                    format!(
                        r#"<a class="option{active}" href="https://session-browser.invalid/groups/permission/{id}/{}/{}">{}</a>"#,
                        permission.slug(),
                        value.slug(),
                        value.label(),
                    )
                })
                .collect::<String>();
                format!(
                    r#"<div class="setting"><span class="label">{}</span><div class="options">{options}</div></div>"#,
                    permission.label(),
                )
            })
            .collect::<String>()
    } else {
        String::new()
    };

    let controls = if can_edit {
        let close = if group.tabs.is_empty() {
            format!(r#"<a class="remove" href="https://session-browser.invalid/groups/close/{id}">Удалить пустую группу</a>"#)
        } else {
            String::new()
        };
        format!(
            r#"<div class="bookmark-controls"><a href="https://session-browser.invalid/groups/open/{id}">Открыть группу</a>{close}</div>
<form class="edit-form" action="https://session-browser.invalid/groups/rename" method="get">
<input type="hidden" name="id" value="{id}">
<label>Название<input name="name" maxlength="64" required value="{}"></label>
<button type="submit">Переименовать</button>
</form>
<div class="bookmark-controls">
<a href="https://session-browser.invalid/groups/color/{id}/8999f7">Лавандовый</a>
<a href="https://session-browser.invalid/groups/color/{id}/5dbb9b">Зелёный</a>
<a href="https://session-browser.invalid/groups/color/{id}/e0a34a">Янтарный</a>
<a href="https://session-browser.invalid/groups/color/{id}/d98bd6">Розовый</a>
<a href="https://session-browser.invalid/groups/color/{id}/clear">Сбросить цвет</a>
</div>
<details class="permission-defaults"><summary>Разрешения группы</summary>
<p class="note">Правила сайта имеют приоритет над группой. Настройка «Спрашивать» остаётся безопасным запретом до появления диалога запроса.</p>
{permission_defaults}
</details>"#,
            escape_html(&group.name),
        )
    } else {
        String::new()
    };
    format!(
        r#"<article class="row group-card" style="border-left:4px solid {color}">
<strong>{}</strong><small>{kind} · {domain} · {} вкладок</small>
<div class="group-tabs">{tabs}</div>{controls}
</article>"#,
        escape_html(&group.name),
        visible_tabs.len(),
    )
}

/// Build the browser identity manager without exposing saved password material.
pub fn accounts_page_url(accounts: &AccountStore, can_edit: bool) -> String {
    let html = accounts_page_html(accounts.as_slice(), can_edit);
    let encoded = CefString::from(&base64_encode(Some(html.as_bytes())));
    let encoded = CefString::from(&uriencode(Some(&encoded), 0)).to_string();
    format!("data:text/html;base64,{encoded}")
}

fn accounts_page_html(accounts: &[Account], can_edit: bool) -> String {
    let create_form = if can_edit {
        r#"<form class="create-form" action="https://session-browser.invalid/accounts/add" method="get">
<h2>Добавить профиль</h2>
<label>Название<input name="name" maxlength="160" placeholder="Например, Работа" required></label>
<label>Логин или e-mail<input name="username" maxlength="160" placeholder="user@example.com" required></label>
<button type="submit">Добавить профиль</button>
</form>"#
    } else {
        ""
    };

    let rows = if accounts.is_empty() {
        r#"<p class="empty">Профили аккаунтов ещё не добавлены.</p>"#.to_owned()
    } else {
        accounts.iter().map(|account| render_account(account, can_edit)).collect::<String>()
    };

    let notice = if can_edit {
        r#"<p class="note">Профили содержат только названия и логины. Секреты сохраняются отдельно в зашифрованном хранилище. <a href="https://session-browser.invalid/vault/open">Открыть хранилище паролей</a>.</p>"#
    } else {
        r#"<p class="note">В анонимном режиме профили и хранилище паролей недоступны.</p>"#
    };
    library_page_html("Профили аккаунтов", &format!("{notice}{create_form}{rows}"))
}

fn render_account(account: &Account, can_edit: bool) -> String {
    let id = escape_html(&account.id);
    let controls = if can_edit {
        format!(
            r#"<div class="bookmark-controls"><a class="remove" href="https://session-browser.invalid/accounts/remove/{id}">Удалить профиль</a></div>
<form class="edit-form" action="https://session-browser.invalid/accounts/update" method="get">
<input type="hidden" name="id" value="{id}">
<label>Название<input name="name" maxlength="160" value="{}"></label>
<label>Логин или e-mail<input name="username" maxlength="160" value="{}"></label>
<button type="submit">Сохранить</button>
</form>"#,
            escape_html(&account.name),
            escape_html(&account.username),
        )
    } else {
        String::new()
    };

    format!(
        r#"<article class="row"><strong>{}</strong><small>{}</small>{controls}</article>"#,
        escape_html(&account.name),
        escape_html(&account.username),
    )
}

fn settings_page_html(settings: &BrowserSettings) -> String {
    let theme_options = [
        (Theme::Dark, "dark", "Тёмная"),
        (Theme::Light, "light", "Светлая"),
        (Theme::System, "system", "Как в системе"),
    ]
    .iter()
    .map(|(theme, value, label)| setting_option("theme", value, label, settings.theme == *theme))
    .collect::<String>();

    let language_options = [
        ("ru", "Русский", settings.language == "ru"),
        ("en", "English", settings.language == "en"),
    ]
    .iter()
    .map(|(value, label, active)| setting_option("language", value, label, *active))
    .collect::<String>();

    let search_provider_options = [
        SearchProvider::Google,
        SearchProvider::Bing,
        SearchProvider::DuckDuckGo,
    ]
    .iter()
    .map(|provider| {
        setting_option(
            "search-provider",
            provider.slug(),
            provider.label(),
            settings.search_provider == *provider,
        )
    })
    .collect::<String>();

    let accent_options = [
        ("8999f7", "Лавандовый"),
        ("5dbb9b", "Зелёный"),
        ("d98bd6", "Розовый"),
        ("e0a34a", "Янтарный"),
        ("5ca8db", "Голубой"),
    ]
    .iter()
    .map(|(value, label)| {
        setting_option(
            "accent",
            value,
            label,
            settings.accent_color.eq_ignore_ascii_case(&format!("#{value}")),
        )
    })
    .collect::<String>();

    let boolean_options = [
        ("sidebar", "Боковая панель", settings.sidebar_enabled),
        ("player", "Мини-плеер", settings.player_enabled),
        ("widgets", "Виджеты стартовой страницы", settings.widgets_enabled),
        ("bookmarks-bar", "Панель закладок", settings.bookmarks_bar_enabled),
        ("clock", "Часы на стартовой странице", settings.show_clock),
        ("clock-seconds", "Показывать секунды", settings.show_clock_seconds),
        ("calendar", "Календарь на стартовой странице", !settings.hidden_widgets.iter().any(|name| name == "calendar")),
        ("battery", "Индикатор батареи", settings.show_battery),
        ("keep-signed-in", "Сохранять временные cookies после перезапуска", settings.keep_signed_in),
        ("open-start-page", "Открывать стартовую страницу при запуске", settings.open_start_page_on_startup),
        ("check-updates", "Проверять обновления при запуске", settings.check_updates_on_start),
        ("auto-suspend", "Автоматически приостанавливать неактивные вкладки", settings.auto_suspend_enabled),
        ("password-save-prompt", "Предлагать сохранение паролей после входа", settings.password_save_prompt_enabled),
    ]
    .iter()
    .map(|(field, label, enabled)| setting_toggle(field, label, *enabled))
    .collect::<String>();

    let suspend_options = [5u16, 15, 30, 60, 120]
        .iter()
        .map(|minutes| {
            setting_option(
                "auto-suspend-minutes",
                &minutes.to_string(),
                &format!("{minutes} мин"),
                settings.auto_suspend_minutes == *minutes,
            )
        })
        .collect::<String>();

    let zoom_options = [
        (0.5_f32, "50%", "0_5"),
        (0.75, "75%", "0_75"),
        (0.9, "90%", "0_9"),
        (1.0, "100%", "1_0"),
        (1.1, "110%", "1_1"),
        (1.25, "125%", "1_25"),
        (1.5, "150%", "1_5"),
        (1.75, "175%", "1_75"),
        (2.0, "200%", "2_0"),
    ]
    .iter()
    .map(|(zoom, label, slug)| {
        setting_option("zoom", slug, label, (settings.zoom - *zoom).abs() < 0.01)
    })
    .collect::<String>();

    #[cfg(target_os = "windows")]
    let update_check_button = r#"<div class="setting"><span class="label">Обновления</span><div class="options"><a class="option" href="https://session-browser.invalid/settings/check-updates">Проверить сейчас</a></div></div>"#;
    #[cfg(not(target_os = "windows"))]
    let update_check_button = "";

    let permission_defaults = crate::shared::sessions::context::SITE_PERMISSION_NAMES
        .iter()
        .map(|permission| {
            let current = settings.permission_default(*permission);
            let options = [
                PermissionDefault::Ask,
                PermissionDefault::Allow,
                PermissionDefault::Deny,
            ]
            .iter()
            .map(|value| {
                setting_option(
                    "permission-default",
                    &format!("{}-{}", permission.slug(), value.slug()),
                    value.label(),
                    current == *value,
                )
            })
            .collect::<String>();
            format!(
                r#"<div class="setting"><span class="label">{}</span><div class="options">{options}</div></div>"#,
                permission.label(),
            )
        })
        .collect::<String>();

    let width_options = [280u16, 320, 380, 460, 560, 680]
        .iter()
        .map(|width| {
            setting_option(
                "side-panel-width",
                &width.to_string(),
                &format!("{width} px"),
                settings.side_panel_width == *width,
            )
        })
        .collect::<String>();

    let split_options = [
        ("0_4", "40 / 60", settings.split_ratio == 0.4),
        ("0_5", "50 / 50", settings.split_ratio == 0.5),
        ("0_6", "60 / 40", settings.split_ratio == 0.6),
    ]
    .iter()
    .map(|(value, label, active)| setting_option("split-ratio", value, label, *active))
    .collect::<String>();

    let weather_city_control = r##"<div class="weather-city-setting">
<label for="weather-city-input">Город для виджета погоды</label>
<div class="weather-city-controls">
<input id="weather-city-input" type="text" maxlength="80" autocomplete="off" placeholder="Например, Paris или Москва" value="__WEATHER_CITY__">
<a class="option" id="weather-city-save" href="#">Сохранить</a>
<a class="option" href="https://session-browser.invalid/settings/set/weather-city/clear">Очистить</a>
</div>
<p class="note">Погода загружается только после выбора города. Название города отправляется Open-Meteo для поиска координат, затем запрашиваются текущие условия. IP-адрес виден этому сервису.</p>
</div>
<script>
(() => {
  const input = document.getElementById("weather-city-input");
  const save = document.getElementById("weather-city-save");
  if (!input || !save) return;
  save.addEventListener("click", event => {
    event.preventDefault();
    const city = input.value.trim();
    if (!city) {
      window.location.href = "https://session-browser.invalid/settings/set/weather-city/clear";
      return;
    }
    const bytes = new TextEncoder().encode(city);
    if (bytes.length > 320) {
      input.setCustomValidity("Название города слишком длинное.");
      input.reportValidity();
      return;
    }
    input.setCustomValidity("");
    const encoded = Array.from(bytes, byte => byte.toString(16).padStart(2, "0")).join("");
    window.location.href = "https://session-browser.invalid/settings/set/weather-city/" + encoded;
  });
})();
</script>"##
    .replace("__WEATHER_CITY__", &escape_html(&settings.weather_city));

    format!(r#"<!doctype html>
<html lang="ru">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Настройки — {{session::browser}} [R]</title>
<style>
:root {{ color-scheme: dark; font-family: Segoe UI, sans-serif; background: #11131a; color: #eef0f7; --accent: {}; }}
body {{ max-width: 980px; margin: 36px auto; padding: 0 24px 48px; }}
h1 {{ font-size: 30px; margin: 0 0 8px; }}
.subtitle {{ color: #a7adbf; margin: 0 0 26px; }}
section {{ padding: 18px 20px; margin: 14px 0; border: 1px solid #343949; border-radius: 14px; background: #1b1f2a; }}
h2 {{ margin: 0 0 14px; font-size: 17px; }}
.setting {{ display: flex; justify-content: space-between; align-items: center; gap: 20px; padding: 11px 0; border-top: 1px solid #303545; }}
.setting:first-of-type {{ border-top: 0; }}
.label {{ font-size: 14px; }}
.options {{ display: flex; flex-wrap: wrap; justify-content: flex-end; gap: 7px; }}
.option {{ display: inline-block; padding: 7px 10px; border: 1px solid #4a5266; border-radius: 9px; color: #c8cee0; font-size: 12px; text-decoration: none; }}
.option.active {{ border-color: var(--accent); background: color-mix(in srgb, var(--accent) 18%, #1b1f2a); color: white; }}
.option:hover {{ border-color: var(--accent); }}
.note {{ color: #929bb0; font-size: 12px; line-height: 1.5; }}
.weather-city-setting {{ display: grid; gap: 9px; padding: 14px 0; border-top: 1px solid #303545; }}
.weather-city-setting label {{ color: #c5cada; font-size: 13px; }}
.weather-city-controls {{ display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }}
.weather-city-controls input {{ flex: 1 1 240px; min-width: 180px; padding: 8px 10px; border: 1px solid #4a5266; border-radius: 9px; background: #111722; color: #fff; font: inherit; }}
.weather-city-controls .option {{ cursor: pointer; }}
@media (max-width: 700px) {{ .setting {{ align-items: flex-start; flex-direction: column; }} .options {{ justify-content: flex-start; }} }}
</style>
</head>
<body>
<h1>Настройки</h1>
<p class="subtitle">Параметры сохраняются в локальном профиле браузера.</p>
<section><h2>Внешний вид</h2>
<div class="setting"><span class="label">Тема</span><div class="options">{theme_options}</div></div>
<div class="setting"><span class="label">Язык</span><div class="options">{language_options}</div></div>
<div class="setting"><span class="label">Акцентный цвет</span><div class="options">{accent_options}</div></div>
<div class="setting"><span class="label">Поисковая система</span><div class="options">{search_provider_options}</div></div>
</section>
<section><h2>Интерфейс</h2>{boolean_options}
<div class="setting"><span class="label">Масштаб страниц</span><div class="options">{zoom_options}</div></div>
<div class="setting"><span class="label">Ширина боковой панели</span><div class="options">{width_options}</div></div>
<div class="setting"><span class="label">Разделение боковой панели</span><div class="options">{split_options}</div></div>
{weather_city_control}
</section>
<section><h2>Разрешения сайтов по умолчанию</h2>
<p class="note">Настройки применяются как общий fallback. Правило конкретного сайта важнее; разрешения группы имеют приоритет над глобальными. «Спрашивать» не даёт разрешение автоматически.</p>
{permission_defaults}
</section>
<section><h2>Производительность и запуск</h2>
<div class="setting"><span class="label">Пауза неактивных вкладок</span><div class="options">{suspend_options}</div></div>
{update_check_button}
<p class="note">Поисковая система применяется к поиску выделенного текста из контекстного меню. Часы, календарь и тема стартовой страницы используют настройки браузера. Сохранение временных cookies влияет на новые CEF-контексты; для изменения уже открытого профиля перезапустите браузер. Автоматическая приостановка вкладок остаётся отдельной задачей. Анонимные профили всегда остаются непостоянными.</p>
</section>
</body>
</html>"#,
        escape_html(&settings.accent_color),
    )
}

fn setting_option(field: &str, value: &str, label: &str, active: bool) -> String {
    let state = if active { " active" } else { "" };
    format!(
        "<a class=\"option{state}\" href=\"https://session-browser.invalid/settings/set/{}/{}\">{}</a>",
        escape_html(field),
        escape_html(value),
        escape_html(label),
    )
}

fn setting_toggle(field: &str, label: &str, enabled: bool) -> String {
    let (value, caption) = if enabled { ("0", "Выкл.") } else { ("1", "Вкл.") };
    let state = if enabled { "включено" } else { "выключено" };
    format!(
        "<div class=\"setting\"><span class=\"label\">{}</span><div class=\"options\"><span class=\"note\">{state}</span><a class=\"option\" href=\"https://session-browser.invalid/settings/set/{}/{}\">{caption}</a></div></div>",
        escape_html(label),
        escape_html(field),
        value,
    )
}

fn history_page_html(history: &[HistoryEntry], show_history: bool) -> String {
    let controls = if show_history {
        r#"<nav class="actions">
<a href="https://session-browser.invalid/history/clear/hour">Очистить за час</a>
<a href="https://session-browser.invalid/history/clear/day">За день</a>
<a href="https://session-browser.invalid/history/clear/week">За неделю</a>
<a href="https://session-browser.invalid/history/clear/month">За месяц</a>
<a href="https://session-browser.invalid/history/clear/all">Всю историю</a>
</nav>
<div class="library-tools">
<input id="history-filter" type="search" placeholder="Поиск по названию или адресу…" aria-label="Поиск по истории">
<button id="export-history" type="button">Экспортировать JSON</button>
<span id="history-count" class="count"></span>
</div>
<script>
(() => {
  const filter = document.getElementById("history-filter");
  const rows = Array.from(document.querySelectorAll(".row"));
  const count = document.getElementById("history-count");
  const update = () => {
    const query = filter.value.trim().toLocaleLowerCase();
    let visible = 0;
    for (const row of rows) {
      const match = row.textContent.toLocaleLowerCase().includes(query);
      row.hidden = !match;
      if (match) visible += 1;
    }
    count.textContent = visible + " из " + rows.length;
  };
  filter.addEventListener("input", update);
  update();
  document.getElementById("export-history").addEventListener("click", () => {
    const entries = rows.map(row => {
      const link = row.querySelector(".entry");
      return {
        title: link.querySelector("strong")?.textContent || "",
        url: link.getAttribute("href") || "",
        visited: link.querySelector(".meta")?.textContent || ""
      };
    });
    const blob = new Blob([JSON.stringify({ version: 1, entries }, null, 2)], { type: "application/json" });
    const objectUrl = URL.createObjectURL(blob);
    const anchor = document.createElement("a");
    anchor.href = objectUrl;
    anchor.download = "session-browser-history.json";
    anchor.click();
    URL.revokeObjectURL(objectUrl);
  });
})();
</script>"#
    } else {
        ""
    };
    let rows = if !show_history {
        r#"<p class="empty">История скрыта в анонимной вкладке.</p>"#.to_owned()
    } else if history.is_empty() {
        r#"<p class="empty">История пока пуста.</p>"#.to_owned()
    } else {
        history.iter().take(500).map(render_history_entry).collect::<String>()
    };

    library_page_html("История", &format!("{controls}{rows}"))
}

fn bookmarks_page_html(bookmarks: &[Bookmark], can_edit: bool) -> String {
    let create_form = if can_edit {
        r#"<form class="create-form" action="https://session-browser.invalid/bookmarks/add" method="get">
<h2>Добавить закладку</h2>
<label>Адрес<input name="url" type="url" maxlength="2048" placeholder="https://example.com/" required></label>
<label>Название<input name="title" maxlength="300" placeholder="Название страницы"></label>
<label>Папка<input name="folder" maxlength="120" placeholder="Например, Работа"></label>
<button type="submit">Сохранить закладку</button>
</form>"#
    } else {
        ""
    };

    let rows = if bookmarks.is_empty() {
        r#"<p class="empty">Закладок пока нет. Добавьте страницу выше или нажмите Ctrl+D на сайте.</p>"#.to_owned()
    } else {
        bookmarks
            .iter()
            .take(500)
            .enumerate()
            .map(|(index, bookmark)| render_bookmark(bookmark, can_edit, index, bookmarks.len()))
            .collect::<String>()
    };

    let tools = if can_edit {
        r#"<div class="library-tools">
<input id="bookmark-filter" type="search" placeholder="Поиск по названию, адресу или папке…" aria-label="Поиск по закладкам">
<button id="export-bookmarks" type="button">Экспортировать JSON</button>
<span id="bookmark-count" class="count"></span>
</div>
<script>
(() => {
  const filter = document.getElementById("bookmark-filter");
  const rows = Array.from(document.querySelectorAll(".row"));
  const count = document.getElementById("bookmark-count");
  const update = () => {
    const query = filter.value.trim().toLocaleLowerCase();
    let visible = 0;
    for (const row of rows) {
      const match = row.textContent.toLocaleLowerCase().includes(query);
      row.hidden = !match;
      if (match) visible += 1;
    }
    count.textContent = visible + " из " + rows.length;
  };
  filter.addEventListener("input", update);
  update();
  document.getElementById("export-bookmarks").addEventListener("click", () => {
    const bookmarks = rows.map(row => {
      const link = row.querySelector(".entry");
      return {
        title: link.querySelector("strong")?.textContent || "",
        url: link.getAttribute("href") || "",
        folder: link.querySelector(".meta")?.textContent || ""
      };
    });
    const blob = new Blob([JSON.stringify({ version: 1, bookmarks }, null, 2)], { type: "application/json" });
    const objectUrl = URL.createObjectURL(blob);
    const anchor = document.createElement("a");
    anchor.href = objectUrl;
    anchor.download = "session-browser-bookmarks.json";
    anchor.click();
    URL.revokeObjectURL(objectUrl);
  });
})();
</script>"#
    } else {
        ""
    };

    library_page_html("Закладки", &format!("{create_form}{tools}{rows}"))
}

fn library_page_html(title: &str, rows: &str) -> String {
    format!(r#"<!doctype html>
<html lang="ru">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{} — {{session::browser}} [R]</title>
<style>
:root {{ color-scheme: dark; font-family: Segoe UI, sans-serif; background: #11131a; color: #eef0f7; }}
body {{ max-width: 920px; margin: 48px auto; padding: 0 24px; }}
h1 {{ font-size: 30px; margin-bottom: 8px; }}
.subtitle {{ color: #a7adbf; margin-bottom: 28px; }}
.row {{ display: flex; flex-direction: column; gap: 7px; padding: 16px 18px; margin: 10px 0; border: 1px solid #343949; border-radius: 12px; background: #1b1f2a; }}
.row:hover {{ border-color: #6678aa; }}
.entry {{ display: flex; flex-direction: column; gap: 7px; color: inherit; text-decoration: none; }}
.row strong {{ font-size: 15px; overflow-wrap: anywhere; }}
.row small {{ color: #a7adbf; font-size: 12px; overflow-wrap: anywhere; }}
.meta {{ color: #8993a9; font-size: 11px; }}
.actions {{ display: flex; flex-wrap: wrap; gap: 14px; padding: 12px 0 20px; }}
.actions a, .remove {{ color: #aebcff; font-size: 12px; text-decoration: none; }}
.actions a:hover, .remove:hover {{ text-decoration: underline; }}
.empty {{ padding: 24px; color: #b8bdcb; background: #1b1f2a; border-radius: 12px; }}
.create-form, .edit-form {{ display: flex; flex-wrap: wrap; align-items: end; gap: 10px; padding: 16px; margin: 12px 0; border: 1px solid #343949; border-radius: 12px; background: #1b1f2a; }}
.create-form h2 {{ flex-basis: 100%; margin: 0 0 4px; font-size: 16px; }}
.create-form label, .edit-form label {{ display: flex; flex: 1 1 180px; flex-direction: column; gap: 5px; color: #a7adbf; font-size: 11px; }}
.create-form input, .edit-form input {{ box-sizing: border-box; width: 100%; min-width: 0; padding: 9px 10px; border: 1px solid #454d61; border-radius: 8px; background: #11131a; color: #eef0f7; font: inherit; font-size: 13px; }}
.create-form button, .edit-form button {{ padding: 9px 13px; border: 1px solid #6678aa; border-radius: 8px; background: #303b5d; color: #fff; cursor: pointer; }}
.bookmark-controls {{ display: flex; flex-wrap: wrap; gap: 12px; align-items: center; }}
.group-card {{ padding-left: 14px; }}
.group-tabs {{ margin: 10px 0; display: grid; gap: 6px; }}
.group-tab {{ display: flex; flex-direction: column; gap: 3px; padding: 8px 10px; border: 1px solid #343949; border-radius: 8px; background: #171b25; }}
.group-tab small {{ overflow-wrap: anywhere; }}
.library-tools {{ display: flex; flex-wrap: wrap; align-items: center; gap: 10px; padding: 8px 0 16px; }}
.library-tools input {{ flex: 1 1 240px; min-width: 180px; padding: 10px 12px; border: 1px solid #454d61; border-radius: 9px; background: #1b1f2a; color: #eef0f7; font: inherit; }}
.library-tools button {{ padding: 10px 13px; border: 1px solid #6678aa; border-radius: 9px; background: #303b5d; color: #fff; cursor: pointer; }}
.library-tools .count {{ color: #929bb0; font-size: 12px; }}
.bookmark-controls a {{ color: #aebcff; font-size: 12px; }}
.edit-form {{ margin: 4px 0 0; padding: 10px; }}
a {{ color: inherit; text-decoration: none; }}
</style>
</head>
<body>
<h1>{}</h1>
<p class="subtitle">Библиотека браузера Session Browser.</p>
{}
</body>
</html>"#, escape_html(title), escape_html(title), rows)
}

fn render_history_entry(entry: &HistoryEntry) -> String {
    let remove_url = encode_library_action_url(
        "history/remove",
        entry.url.as_bytes(),
    );
    let remove = remove_url
        .map(|url| format!("<a class=\"remove\" href=\"{url}\">Удалить</a>"))
        .unwrap_or_default();
    format!(
        "<article class=\"row\"><a class=\"entry\" href=\"{}\"><strong>{}</strong><small>{}</small><span class=\"meta\">Посещено: {}</span></a>{remove}</article>",
        escape_html(&entry.url),
        escape_html(&entry.title),
        escape_html(&entry.url),
        entry.visited_at,
    )
}

fn render_bookmark(
    bookmark: &Bookmark,
    can_edit: bool,
    position: usize,
    total: usize,
) -> String {
    let folder = bookmark.folder.as_deref().unwrap_or("Без папки");
    let id = escape_html(&bookmark.id);
    let controls = if can_edit {
        let move_up = if position > 0 {
            format!(
                r#"<a href="https://session-browser.invalid/bookmarks/move/{id}/up">↑ Выше</a>"#
            )
        } else {
            String::new()
        };
        let move_down = if position + 1 < total {
            format!(
                r#"<a href="https://session-browser.invalid/bookmarks/move/{id}/down">↓ Ниже</a>"#
            )
        } else {
            String::new()
        };
        format!(
            r#"<div class="bookmark-controls">{move_up}{move_down}<a class="remove" href="https://session-browser.invalid/bookmarks/remove/{id}">Удалить</a></div>
<form class="edit-form" action="https://session-browser.invalid/bookmarks/update" method="get">
<input type="hidden" name="id" value="{id}">
<label>Название<input name="title" maxlength="300" value="{}"></label>
<label>Папка<input name="folder" maxlength="120" value="{}"></label>
<button type="submit">Сохранить</button>
</form>"#,
            escape_html(&bookmark.title),
            escape_html(bookmark.folder.as_deref().unwrap_or("")),
        )
    } else {
        String::new()
    };

    format!(
        r#"<article class="row"><a class="entry" href="{}"><strong>{}</strong><small>{}</small><span class="meta">{}</span></a>{controls}</article>"#,
        escape_html(&bookmark.url),
        escape_html(&bookmark.title),
        escape_html(&bookmark.url),
        escape_html(folder),
    )
}

/// Encode arbitrary URL bytes as a route-safe hexadecimal path segment.
fn encode_library_action_url(action: &str, value: &[u8]) -> Option<String> {
    if value.len() > 4096 {
        return None;
    }
    let mut encoded = String::with_capacity(value.len() * 2);
    for byte in value {
        use std::fmt::Write as _;
        write!(&mut encoded, "{byte:02x}").ok()?;
    }
    Some(format!("https://session-browser.invalid/{action}/{encoded}"))
}

fn downloads_page_html(downloads: &[DownloadRecord], show_downloads: bool) -> String {
    let (controls, rows) = if !show_downloads {
        (
            "",
            "<p class=\"empty\">Загрузки скрыты в анонимной вкладке.</p>".to_owned(),
        )
    } else {
        let controls = if downloads.iter().any(|record| !matches!(
            record.status,
            DownloadStatus::InProgress | DownloadStatus::Paused
        )) {
            r#"<nav class="actions"><a href="https://session-browser.invalid/downloads/clear/finished">Убрать завершённые из списка</a></nav>"#
        } else {
            ""
        };
        let rows = if downloads.is_empty() {
            "<p class=\"empty\">Загрузок пока нет.</p>".to_owned()
        } else {
            downloads.iter().rev().take(100).map(render_download).collect::<String>()
        };
        (controls, rows)
    };

    format!(r#"<!doctype html>
<html lang="ru">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Загрузки — {{session::browser}} [R]</title>
<style>
:root {{ color-scheme: dark; font-family: Segoe UI, sans-serif; background: #11131a; color: #eef0f7; }}
body {{ max-width: 920px; margin: 48px auto; padding: 0 24px; }}
h1 {{ font-size: 30px; margin-bottom: 8px; }}
.subtitle {{ color: #a7adbf; margin-bottom: 28px; }}
.download {{ padding: 18px 20px; margin: 12px 0; border: 1px solid #343949; border-radius: 12px; background: #1b1f2a; }}
.file {{ font-size: 16px; font-weight: 600; overflow-wrap: anywhere; }}
.source {{ display: block; margin-top: 7px; color: #a7adbf; font-size: 13px; overflow-wrap: anywhere; }}
.meta {{ display: flex; justify-content: space-between; gap: 16px; margin-top: 12px; color: #a7adbf; font-size: 13px; }}
.status {{ color: #b7c5ff; }}
progress {{ width: 100%; height: 7px; margin-top: 12px; }}
.actions {{ display: flex; flex-wrap: wrap; gap: 16px; margin-top: 14px; }}
.actions a {{ color: #aebcff; font-size: 13px; text-decoration: none; }}
.actions a:hover {{ text-decoration: underline; }}
.empty {{ padding: 24px; color: #b8bdcb; background: #1b1f2a; border-radius: 12px; }}
</style>
</head>
<body>
<h1>Загрузки</h1>
<p class="subtitle">Файлы сохраняются в отдельной папке профиля Session Browser.</p>
{controls}
{rows}
</body>
</html>"#)
}

fn render_download(record: &DownloadRecord) -> String {
    let status = match record.status {
        DownloadStatus::InProgress => "Загружается",
        DownloadStatus::Paused => "Приостановлено",
        DownloadStatus::Completed => "Завершено",
        DownloadStatus::Failed => "Ошибка",
        DownloadStatus::Cancelled => "Отменено",
    };
    let received = format_bytes(record.received_bytes);
    let total = record.total_bytes.map(format_bytes).unwrap_or_else(|| "—".to_owned());
    let progress = record.progress().map(|value| (value * 100.0).round() as u32);
    let progress_markup = if matches!(record.status, DownloadStatus::InProgress | DownloadStatus::Paused) {
        match progress {
            Some(percent) => format!("<progress max=\"100\" value=\"{percent}\"></progress>"),
            None => "<progress></progress>".to_owned(),
        }
    } else {
        String::new()
    };
    let id = escape_html(&record.id);
    let actions = match record.status {
        DownloadStatus::Completed => format!(
            "<div class=\"actions\"><a href=\"https://session-browser.invalid/downloads/open/{id}\">Открыть файл</a><a href=\"https://session-browser.invalid/downloads/reveal/{id}\">Показать в папке</a><a href=\"https://session-browser.invalid/downloads/remove/{id}\">Убрать из списка</a></div>"
        ),
        DownloadStatus::Failed | DownloadStatus::Cancelled => format!(
            "<div class=\"actions\"><a href=\"https://session-browser.invalid/downloads/remove/{id}\">Убрать из списка</a></div>"
        ),
        DownloadStatus::InProgress => format!(
            "<div class=\"actions\"><a href=\"https://session-browser.invalid/downloads/pause/{id}\">Пауза</a><a href=\"https://session-browser.invalid/downloads/cancel/{id}\">Отменить</a></div>"
        ),
        DownloadStatus::Paused => format!(
            "<div class=\"actions\"><a href=\"https://session-browser.invalid/downloads/resume/{id}\">Продолжить</a><a href=\"https://session-browser.invalid/downloads/cancel/{id}\">Отменить</a></div>"
        ),
    };

    format!(
        "<article class=\"download\"><div class=\"file\">{}</div><span class=\"source\">{}</span><div class=\"meta\"><span class=\"status\">{status}</span><span>{received} / {total}</span></div>{progress_markup}{actions}</article>",
        escape_html(&record.file_name),
        escape_html(&record.url),
    )
}

fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["Б", "КБ", "МБ", "ГБ"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn start_page_html(
    library: &BrowserLibrary,
    show_history: bool,
    settings: &BrowserSettings,
) -> String {
    let template = include_str!("../../../resources/home.html");
    let stylesheet = include_str!("../../../resources/home.css");
    let bookmarks = if library.bookmarks.as_slice().is_empty() {
        "<p class=\"library-empty\">Здесь появятся сохранённые страницы.</p>".to_owned()
    } else {
        library
            .bookmarks
            .as_slice()
            .iter()
            .take(MAX_START_PAGE_BOOKMARKS)
            .map(|bookmark| render_library_link(&bookmark.url, &bookmark.title))
            .collect::<String>()
    };

    let history = if !show_history {
        "<p class=\"library-empty\">История скрыта в анонимной вкладке.</p>".to_owned()
    } else if library.history.as_slice().is_empty() {
        "<p class=\"library-empty\">Недавно открытых страниц пока нет.</p>".to_owned()
    } else {
        library
            .history
            .as_slice()
            .iter()
            .take(MAX_START_PAGE_HISTORY)
            .map(|entry| render_library_link(&entry.url, &entry.title))
            .collect::<String>()
    };

    let theme = match settings.theme {
        Theme::Dark => "dark",
        Theme::Light => "light",
        Theme::System => "system",
    };
    let accent = if settings.accent_color.len() == 7
        && settings.accent_color.starts_with('#')
        && settings.accent_color[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        settings.accent_color.as_str()
    } else {
        "#8999f7"
    };
    let theme_attributes = format!(
        "data-theme=\"{theme}\" data-locale=\"{}\" style=\"--accent:{}\"",
        escape_html(&settings.language),
        accent,
    );
    let widgets = start_page_widgets_html(settings);

    template
        .replace("<!-- session-browser-css -->", &format!("<style>{stylesheet}</style>"))
        .replace("<html lang=\"ru\">", &format!("<html lang=\"{}\">", escape_html(&settings.language)))
        .replace("<body data-theme=\"dark\" data-locale=\"ru\" style=\"--accent:#8999f7\">", &format!("<body {theme_attributes}>"))
        .replace("<!-- session-browser-search-action -->", settings.search_provider.search_form_action())
        .replace("<!-- session-browser-widgets -->", &widgets)
        .replace("<!-- session-browser-bookmarks -->", &bookmarks)
        .replace("<!-- session-browser-history -->", &history)
}

/// Render only locally available start-page widgets. No remote service or
/// account data is loaded while the user is on the bundled start page.
fn start_page_widgets_html(settings: &BrowserSettings) -> String {
    if !settings.widgets_enabled {
        return String::new();
    }

    let mut widgets = String::new();
    if settings.show_clock {
        widgets.push_str(
            r#"<article class="widget clock-widget">
  <div class="widget-label">МЕСТНОЕ ВРЕМЯ</div>
  <time id="start-clock" class="clock-time" aria-label="Текущее время">--:--</time>
  <div id="start-date" class="widget-subtitle"></div>
</article>"#,
        );
    }
    if !settings.hidden_widgets.iter().any(|name| name == "calendar") {
        widgets.push_str(
            r#"<article class="widget calendar-widget" aria-label="Календарь">
  <div class="widget-label">КАЛЕНДАРЬ</div>
  <div class="calendar-heading">
    <strong id="start-calendar-title"></strong>
    <div class="calendar-nav">
      <button id="calendar-prev" type="button" aria-label="Предыдущий месяц">‹</button>
      <button id="calendar-next" type="button" aria-label="Следующий месяц">›</button>
    </div>
  </div>
  <div id="start-calendar-weekdays" class="calendar-weekdays"></div>
  <div id="start-calendar-days" class="calendar-days"></div>
</article>"#,
        );
    }
    if !settings.weather_city.trim().is_empty() {
        let (heading, refresh_label, loading_label, attribution) = if settings.language == "en" {
            ("CURRENT WEATHER", "Refresh weather", "Loading weather…", "Weather data by Open-Meteo.com")
        } else {
            ("ПОГОДА СЕЙЧАС", "Обновить погоду", "Загружаем данные…", "Данные: Open-Meteo")
        };
        widgets.push_str(&format!(
            r#"<article class="widget weather-widget" data-weather-city="{}">
  <div class="weather-heading">
    <div><div class="widget-label">{heading}</div><strong id="weather-place">{}</strong></div>
    <button id="weather-refresh" class="weather-refresh" type="button" aria-label="{refresh_label}">↻</button>
  </div>
  <div class="weather-main">
    <span id="weather-icon" class="weather-icon" aria-hidden="true">🌤️</span>
    <strong id="weather-temperature" class="weather-temperature">—°</strong>
    <span id="weather-description" class="weather-description">{loading_label}</span>
  </div>
  <div class="weather-details">
    <span>{feels_label} <strong id="weather-feels-like">—</strong></span>
    <span>{humidity_label} <strong id="weather-humidity">—</strong></span>
    <span>{wind_label} <strong id="weather-wind">—</strong></span>
  </div>
  <div id="weather-status" class="weather-status" role="status">{loading_label}</div>
  <div class="weather-attribution"><a href="https://open-meteo.com/en/licence" target="_blank" rel="noopener noreferrer">{attribution}</a></div>
</article>"#,
            escape_html(settings.weather_city.trim()),
            escape_html(settings.weather_city.trim()),
            feels_label = if settings.language == "en" { "Feels like" } else { "Ощущается" },
            humidity_label = if settings.language == "en" { "Humidity" } else { "Влажность" },
            wind_label = if settings.language == "en" { "Wind" } else { "Ветер" },
        ));
    }
    if widgets.is_empty() {
        return String::new();
    }

    let show_seconds = if settings.show_clock_seconds { "true" } else { "false" };
    let locale = if settings.language == "en" { "en-GB" } else { "ru-RU" };
    let mut html = String::from(
        r#"<section class="widgets">
  <div class="section-title">Виджеты</div>
  <div class="widget-grid">__WIDGETS__</div>
</section>
<script>
(() => {
  const locale = "__LOCALE__";
  const showSeconds = __SHOW_SECONDS__;
  const clock = document.getElementById("start-clock");
  const date = document.getElementById("start-date");
  const weather = document.querySelector(".weather-widget");
  const updateClock = () => {
    const now = new Date();
    if (clock) {
      clock.textContent = new Intl.DateTimeFormat(locale, {
        hour: "2-digit", minute: "2-digit", ...(showSeconds ? { second: "2-digit" } : {})
      }).format(now);
    }
    if (date) {
      date.textContent = new Intl.DateTimeFormat(locale, {
        weekday: "long", day: "numeric", month: "long", year: "numeric"
      }).format(now);
    }
  };
  if (clock || date) {
    updateClock();
    window.setInterval(updateClock, 1000);
  }

  if (weather) {
    const city = weather.dataset.weatherCity;
    const place = document.getElementById("weather-place");
    const icon = document.getElementById("weather-icon");
    const temperature = document.getElementById("weather-temperature");
    const description = document.getElementById("weather-description");
    const feelsLike = document.getElementById("weather-feels-like");
    const humidity = document.getElementById("weather-humidity");
    const wind = document.getElementById("weather-wind");
    const status = document.getElementById("weather-status");
    const refresh = document.getElementById("weather-refresh");
    const language = locale.startsWith("en") ? "en" : "ru";
    let loading = false;
    let activeController = null;

    const conditions = {
      0: ["☀️", "Ясно", "Clear sky"],
      1: ["🌤️", "Преимущественно ясно", "Mainly clear"],
      2: ["⛅", "Переменная облачность", "Partly cloudy"],
      3: ["☁️", "Пасмурно", "Overcast"],
      45: ["🌫️", "Туман", "Fog"],
      48: ["🌫️", "Изморозевый туман", "Depositing rime fog"],
      51: ["🌦️", "Лёгкая морось", "Light drizzle"],
      53: ["🌦️", "Морось", "Drizzle"],
      55: ["🌧️", "Сильная морось", "Dense drizzle"],
      56: ["🌧️", "Ледяная морось", "Freezing drizzle"],
      57: ["🌧️", "Сильная ледяная морось", "Dense freezing drizzle"],
      61: ["🌧️", "Небольшой дождь", "Slight rain"],
      63: ["🌧️", "Дождь", "Rain"],
      65: ["🌧️", "Сильный дождь", "Heavy rain"],
      66: ["🌧️", "Ледяной дождь", "Freezing rain"],
      67: ["🌧️", "Сильный ледяной дождь", "Heavy freezing rain"],
      71: ["🌨️", "Небольшой снег", "Slight snow"],
      73: ["🌨️", "Снег", "Snow"],
      75: ["❄️", "Сильный снег", "Heavy snow"],
      77: ["❄️", "Снежная крупа", "Snow grains"],
      80: ["🌦️", "Ливень", "Rain showers"],
      81: ["🌧️", "Сильные ливни", "Heavy showers"],
      82: ["⛈️", "Очень сильные ливни", "Violent showers"],
      85: ["🌨️", "Снегопад", "Snow showers"],
      86: ["❄️", "Сильный снегопад", "Heavy snow showers"],
      95: ["⛈️", "Гроза", "Thunderstorm"],
      96: ["⛈️", "Гроза с градом", "Thunderstorm with hail"],
      99: ["⛈️", "Сильная гроза с градом", "Heavy thunderstorm with hail"]
    };

    const showWeatherError = message => {
      description.textContent = language === "en" ? "Unavailable" : "Недоступно";
      status.textContent = message;
    };

    const loadWeather = async () => {
      if (loading) return;
      loading = true;
      if (activeController) activeController.abort();
      activeController = new AbortController();
      const timeout = window.setTimeout(() => activeController.abort(), 15000);
      status.textContent = language === "en" ? "Updating weather…" : "Обновляем погоду…";
      try {
        const geocodingUrl = new URL("https://geocoding-api.open-meteo.com/v1/search");
        geocodingUrl.search = new URLSearchParams({
          name: city,
          count: "1",
          language: language,
          format: "json"
        }).toString();
        const geocodingResponse = await fetch(geocodingUrl, {
          signal: activeController.signal,
          cache: "no-store"
        });
        if (!geocodingResponse.ok) throw new Error("geocoding");
        const geocoding = await geocodingResponse.json();
        const location = Array.isArray(geocoding.results) ? geocoding.results[0] : null;
        if (!location) {
          showWeatherError(language === "en" ? "City not found. Change it in Settings." : "Город не найден. Измените его в настройках.");
          return;
        }

        const forecastUrl = new URL("https://api.open-meteo.com/v1/forecast");
        forecastUrl.search = new URLSearchParams({
          latitude: String(location.latitude),
          longitude: String(location.longitude),
          current: "temperature_2m,apparent_temperature,relative_humidity_2m,weather_code,wind_speed_10m",
          timezone: "auto"
        }).toString();
        const forecastResponse = await fetch(forecastUrl, {
          signal: activeController.signal,
          cache: "no-store"
        });
        if (!forecastResponse.ok) throw new Error("forecast");
        const forecast = await forecastResponse.json();
        const current = forecast.current;
        if (!current || !Number.isFinite(current.temperature_2m)) throw new Error("missing-current");

        const condition = conditions[current.weather_code] || ["🌡️", language === "en" ? "Current conditions" : "Текущие условия", "Current conditions"];
        const placeParts = [location.name, location.admin1, location.country].filter(Boolean);
        place.textContent = placeParts.join(", ");
        icon.textContent = condition[0];
        temperature.textContent = Math.round(current.temperature_2m) + "°";
        description.textContent = condition[language === "en" ? 2 : 1];
        feelsLike.textContent = Number.isFinite(current.apparent_temperature)
          ? Math.round(current.apparent_temperature) + "°" : "—";
        humidity.textContent = Number.isFinite(current.relative_humidity_2m)
          ? Math.round(current.relative_humidity_2m) + "%" : "—";
        wind.textContent = Number.isFinite(current.wind_speed_10m)
          ? Math.round(current.wind_speed_10m) + (language === "en" ? " km/h" : " км/ч") : "—";
        const updatedAt = typeof current.time === "string"
          ? current.time.split("T").pop().slice(0, 5)
          : "";
        status.textContent = updatedAt
          ? (language === "en" ? "City local time " : "Местное время города ") + updatedAt
          : (language === "en" ? "Updated" : "Данные обновлены");
      } catch (error) {
        const message = error && error.name === "AbortError"
          ? (language === "en" ? "Request timed out. Try again." : "Время ожидания истекло. Повторите попытку.")
          : (language === "en" ? "Weather service is unavailable. Try again later." : "Сервис погоды недоступен. Попробуйте позже.");
        showWeatherError(message);
      } finally {
        window.clearTimeout(timeout);
        loading = false;
      }
    };

    if (refresh) refresh.addEventListener("click", loadWeather);
    loadWeather();
    window.setInterval(loadWeather, 30 * 60 * 1000);
  }

  const calendarTitle = document.getElementById("start-calendar-title");
  const weekdays = document.getElementById("start-calendar-weekdays");
  const days = document.getElementById("start-calendar-days");
  if (calendarTitle && weekdays && days) {
    const today = new Date();
    let monthCursor = new Date(today.getFullYear(), today.getMonth(), 1);
    const weekdayFormatter = new Intl.DateTimeFormat(locale, { weekday: "short" });
    const dateFormatter = new Intl.DateTimeFormat(locale, { month: "long", year: "numeric" });
    const monday = new Date(2024, 0, 1);
    for (let index = 0; index < 7; index += 1) {
      const day = new Date(monday.getFullYear(), monday.getMonth(), monday.getDate() + index);
      const label = document.createElement("span");
      label.textContent = weekdayFormatter.format(day);
      weekdays.append(label);
    }
    const renderCalendar = () => {
      calendarTitle.textContent = dateFormatter.format(monthCursor);
      days.replaceChildren();
      const firstWeekday = (monthCursor.getDay() + 6) % 7;
      const daysInMonth = new Date(monthCursor.getFullYear(), monthCursor.getMonth() + 1, 0).getDate();
      const totalCells = Math.ceil((firstWeekday + daysInMonth) / 7) * 7;
      for (let cell = 0; cell < totalCells; cell += 1) {
        const dayNumber = cell - firstWeekday + 1;
        const dateValue = new Date(monthCursor.getFullYear(), monthCursor.getMonth(), dayNumber);
        const cellNode = document.createElement("span");
        const inMonth = dayNumber >= 1 && dayNumber <= daysInMonth;
        cellNode.className = "calendar-day" + (inMonth ? "" : " adjacent");
        if (inMonth && dateValue.getFullYear() === today.getFullYear()
            && dateValue.getMonth() === today.getMonth()
            && dateValue.getDate() === today.getDate()) {
          cellNode.classList.add("today");
        }
        cellNode.textContent = String(dateValue.getDate());
        days.append(cellNode);
      }
    };
    document.getElementById("calendar-prev").addEventListener("click", () => {
      monthCursor = new Date(monthCursor.getFullYear(), monthCursor.getMonth() - 1, 1);
      renderCalendar();
    });
    document.getElementById("calendar-next").addEventListener("click", () => {
      monthCursor = new Date(monthCursor.getFullYear(), monthCursor.getMonth() + 1, 1);
      renderCalendar();
    });
    renderCalendar();
  }
})();
</script>"#,
    );
    html = html.replace("__WIDGETS__", &widgets);
    html = html.replace("__LOCALE__", locale);
    html = html.replace("__SHOW_SECONDS__", show_seconds);
    html
}

fn render_library_link(url: &str, title: &str) -> String {
    let label = if title.trim().is_empty() {
        url
    } else {
        title
    };
    format!(
        "<a class=\"library-tile\" href=\"{}\"><strong>{}</strong><small>{}</small></a>",
        escape_html(url),
        escape_html(label),
        escape_html(url),
    )
}

fn escape_html(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;
    use session_browser_core::data::{Bookmark, DownloadRecord, DownloadStatus};

    #[test]
    fn start_page_uses_saved_search_provider_and_hides_private_history() {
        let library = BrowserLibrary::default();
        for (provider, expected) in [
            (SearchProvider::Google, "https://www.google.com/search"),
            (SearchProvider::Bing, "https://www.bing.com/search"),
            (SearchProvider::DuckDuckGo, "https://duckduckgo.com/"),
        ] {
            let mut settings = BrowserSettings::default();
            settings.search_provider = provider;
            let regular = start_page_html(&library, true, &settings);
            assert!(regular.contains(&format!("action=\"{expected}\"")));
            assert!(!regular.contains("session-browser-search-action"));
            let private = start_page_html(&library, false, &settings);
            assert!(private.contains("История скрыта в анонимной вкладке"));
        }
    }

    #[test]
    fn weather_widget_is_opt_in_and_escapes_the_selected_city() {
        let mut settings = BrowserSettings::default();
        settings.widgets_enabled = true;
        settings.weather_city = "Paris <Centre>".to_owned();

        let widget_markup = start_page_widgets_html(&settings);
        assert!(widget_markup.contains("class=\"widget weather-widget\""));
        assert!(widget_markup.contains("data-weather-city=\"Paris &lt;Centre&gt;\""));
        assert!(widget_markup.contains("geocoding-api.open-meteo.com"));
        assert!(widget_markup.contains("api.open-meteo.com/v1/forecast"));
        assert!(widget_markup.contains("open-meteo.com/en/licence"));

        let html = start_page_html(&BrowserLibrary::default(), true, &settings);
        assert!(html.contains("class=\"widget weather-widget\""));
        assert!(html.contains("data-weather-city=\"Paris &lt;Centre&gt;\""));

        settings.widgets_enabled = false;
        let disabled = start_page_html(&BrowserLibrary::default(), true, &settings);
        // Styles and the guarded JS loader are part of the shared start-page
        // template, but no weather card (and therefore no fetch) is activated.
        assert!(!disabled.contains("<article class=\"widget weather-widget\""));
        assert!(!disabled.contains("data-weather-city="));
    }

    #[test]
    fn weather_city_is_editable_from_settings_and_escaped_in_the_input() {
        let mut settings = BrowserSettings::default();
        settings.weather_city = "Paris \"& <Centre>".to_owned();
        let html = settings_page_html(&settings);
        assert!(html.contains("weather-city-input"));
        assert!(html.contains("Paris &quot;&amp; &lt;Centre&gt;"));
        assert!(html.contains("settings/set/weather-city/clear"));
        assert!(html.contains("TextEncoder"));
    }

    #[test]
    fn settings_page_exposes_supported_global_zoom_levels() {
        let mut settings = BrowserSettings::default();
        settings.zoom = 1.25;
        let html = settings_page_html(&settings);

        assert!(html.contains("Масштаб страниц"));
        assert!(html.contains("settings/set/zoom/0_5"));
        assert!(html.contains("settings/set/zoom/1_25"));
        assert!(html.contains("settings/set/zoom/2_0"));
        assert!(html.contains("settings/set/zoom/1_25\">125%</a>"));
    }

    #[test]
    fn settings_page_exposes_calendar_visibility_control() {
        let settings = BrowserSettings::default();
        let html = settings_page_html(&settings);
        assert!(html.contains("Календарь на стартовой странице"));
        assert!(html.contains("settings/set/calendar/1"));

        let mut visible = settings;
        visible.hidden_widgets.retain(|name| name != "calendar");
        let html = settings_page_html(&visible);
        assert!(html.contains("settings/set/calendar/0"));
    }

    #[test]
    fn start_page_widgets_follow_saved_visibility_and_language_settings() {
        let library = BrowserLibrary::default();
        let mut settings = BrowserSettings::default();
        settings.show_clock_seconds = true;
        settings.language = "en".to_owned();
        settings.hidden_widgets.retain(|name| name != "calendar");
        let regular = start_page_html(&library, true, &settings);
        assert!(regular.contains("id=\"start-clock\""));
        assert!(regular.contains("id=\"start-calendar-days\""));
        assert!(regular.contains("const locale = \"en-GB\";"));
        assert!(regular.contains("const showSeconds = true;"));
        assert!(regular.contains("data-theme=\"dark\" data-locale=\"en\""));
        assert!(regular.contains("--accent:#8999f7"));

        settings.show_clock = false;
        settings.hidden_widgets.push("calendar".to_owned());
        let without_widgets = start_page_html(&library, true, &settings);
        assert!(!without_widgets.contains("id=\"start-clock\""));
        assert!(!without_widgets.contains("id=\"start-calendar-days\""));
        assert!(!without_widgets.contains("id=\"calendar-prev\""));

        settings.widgets_enabled = false;
        let globally_disabled = start_page_html(&library, true, &settings);
        assert!(!globally_disabled.contains("class=\"widgets\""));
    }

    #[test]
    fn settings_page_exposes_all_supported_search_providers() {
        let mut settings = BrowserSettings::default();
        settings.search_provider = SearchProvider::Bing;
        let html = settings_page_html(&settings);

        assert!(html.contains("search-provider/google"));
        assert!(html.contains("search-provider/bing"));
        assert!(html.contains("search-provider/duckduckgo"));
        assert!(html.contains("Поисковая система"));
        assert!(html.contains("search-provider/bing\">Bing</a>"));
    }

    #[test]
    fn site_permission_page_shows_scoped_decisions_and_hides_mutations_in_private_tabs() {
        let permissions = vec![
            (PermissionName::MediaAudio, Some(PermissionDecision::Allow)),
            (PermissionName::Notifications, Some(PermissionDecision::Deny)),
        ];
        let inherited = vec![
            (PermissionName::MediaAudio, PermissionDefault::Allow),
            (PermissionName::Geolocation, PermissionDefault::Allow),
            (PermissionName::Notifications, PermissionDefault::Ask),
        ];
        let regular = site_permissions_page_html(
            "https://example.com",
            &permissions,
            &inherited,
            true,
        );
        assert!(regular.contains("Микрофон"));
        assert!(regular.contains("Разрешено"));
        assert!(regular.contains("Уведомления"));
        assert!(regular.contains("правило сайта"));
        assert!(regular.contains("Ask: запросы пока запрещены"));
        assert!(regular.contains("правилу группы/браузера"));
        assert!(regular.contains("/permissions/set/media-audio/allow/"));
        assert!(regular.contains("/permissions/reset/notifications/"));

        let private = site_permissions_page_html(
            "https://example.com",
            &permissions,
            &inherited,
            false,
        );
        assert!(private.contains("анонимной вкладке"));
        assert!(private.contains("Ask: запросы пока запрещены"));
        assert!(!private.contains("Разрешено (правило сайта)"));
        assert!(!private.contains("Разрешено по правилу группы/браузера"));
        assert!(!private.contains("/permissions/set/"));
        assert!(!private.contains("/permissions/reset/"));
    }

    #[test]
    fn bookmarks_page_has_live_search_and_safe_json_export() {
        let bookmarks = vec![Bookmark {
            id: "bookmark_one".into(),
            title: "Example".into(),
            url: "https://example.com/".into(),
            folder: Some("Work".into()),
        }];
        let regular = bookmarks_page_html(&bookmarks, true);
        assert!(regular.contains("bookmark-filter"));
        assert!(regular.contains("export-bookmarks"));
        assert!(regular.contains("session-browser-bookmarks.json"));
        assert!(regular.contains("Work"));

        let private = bookmarks_page_html(&bookmarks, false);
        assert!(!private.contains("bookmark-filter"));
        assert!(!private.contains("export-bookmarks"));
        assert!(!private.contains("bookmarks/add"));
    }

    #[test]
    fn group_manager_never_exposes_anonymous_tab_metadata() {
        use session_browser_core::tabs::tab::{TabRef, WorkspaceTab};

        let group = WorkspaceGroup {
            id: "group_main".into(),
            kind: GroupKind::NormalBrowser,
            name: "Личное".into(),
            color: None,
            domain: None,
            permission_defaults: Default::default(),
            tabs: vec![
                WorkspaceTab {
                    identity: TabRef {
                        id: "tab_regular".into(),
                        anonymous: false,
                    },
                    url: Some("https://regular.example/".into()),
                    title: "Обычная вкладка".into(),
                    pinned: false,
                },
                WorkspaceTab {
                    identity: TabRef {
                        id: "tab_private".into(),
                        anonymous: true,
                    },
                    url: Some("https://private.example/secret".into()),
                    title: "Секретная приватная вкладка".into(),
                    pinned: false,
                },
            ],
        };

        let regular = groups_page_html(std::slice::from_ref(&group), true);
        assert!(regular.contains("Обычная вкладка"));
        assert!(!regular.contains("Секретная приватная вкладка"));
        assert!(regular.contains("1 вкладок"));

        let private = groups_page_html(std::slice::from_ref(&group), false);
        assert!(private.contains("Список групп скрыт"));
        assert!(!private.contains("group_main"));
        assert!(!private.contains("regular.example"));
        assert!(!private.contains("private.example"));
    }

    #[test]
    fn group_manager_has_editable_and_read_only_views() {
        let groups = vec![WorkspaceGroup {
            id: "group_main".into(),
            kind: GroupKind::NormalBrowser,
            name: "<Личное>".into(),
            color: Some("#5dbb9b".into()),
            domain: None,
            permission_defaults: Default::default(),
            tabs: Vec::new(),
        }];
        let editable = groups_page_html(&groups, true);
        assert!(editable.contains("groups/create"));
        assert!(editable.contains("groups/rename"));
        assert!(editable.contains("groups/color/group_main/5dbb9b"));
        assert!(editable.contains("groups/open/group_main"));
        assert!(editable.contains("groups/close/group_main"));
        assert!(editable.contains("&lt;Личное&gt;"));

        let read_only = groups_page_html(&groups, false);
        assert!(!read_only.contains("groups/create"));
        assert!(!read_only.contains("groups/rename"));
        assert!(!read_only.contains("groups/color/"));
        assert!(!read_only.contains("groups/open/"));
        assert!(!read_only.contains("groups/close/"));
    }

    #[test]
    fn account_manager_renders_identity_metadata_without_password_material() {
        let mut accounts = AccountStore::default();
        let mut account = Account::new("account_personal", "Personal", "user@example.test");
        account.encrypted_password = Some("opaque-secret-payload".into());
        account.has_password = true;
        accounts.add(account).unwrap();

        let html = accounts_page_html(accounts.as_slice(), true);
        assert!(html.contains("accounts/add"));
        assert!(html.contains("accounts/update"));
        assert!(html.contains("accounts/remove/account_personal"));
        assert!(html.contains("Personal"));
        assert!(html.contains("user@example.test"));
        assert!(html.contains("vault/open"));
        assert!(html.contains("зашифрованном хранилище"));
        assert!(!html.contains("opaque-secret-payload"));
        assert!(!html.contains("password="));

        let read_only = accounts_page_html(accounts.as_slice(), false);
        assert!(!read_only.contains("accounts/add"));
        assert!(!read_only.contains("accounts/update"));
        assert!(!read_only.contains("accounts/remove/"));
        assert!(!read_only.contains("vault/open"));
    }

    #[test]
    fn bookmark_manager_renders_create_edit_folder_and_order_controls() {
        let bookmarks = vec![
            Bookmark {
                id: "bookmark_one".into(),
                title: "<unsafe title>".into(),
                url: "https://example.com/?a=1&b=2".into(),
                folder: Some("Work & home".into()),
            },
            Bookmark {
                id: "bookmark_two".into(),
                title: "Second".into(),
                url: "https://example.org/".into(),
                folder: None,
            },
        ];
        let html = bookmarks_page_html(&bookmarks, true);
        assert!(html.contains("bookmarks/add"));
        assert!(html.contains("bookmarks/update"));
        assert!(html.contains("bookmarks/move/bookmark_one/down"));
        assert!(html.contains("bookmarks/move/bookmark_two/up"));
        assert!(!html.contains("bookmarks/move/bookmark_one/up"));
        assert!(html.contains("&lt;unsafe title&gt;"));
        assert!(html.contains("Work &amp; home"));

        let read_only = bookmarks_page_html(&bookmarks, false);
        assert!(!read_only.contains("bookmarks/add"));
        assert!(!read_only.contains("bookmarks/update"));
        assert!(!read_only.contains("bookmarks/move/"));
        assert!(!read_only.contains("bookmarks/remove/"));
    }

    #[test]
    fn settings_page_renders_current_preferences_and_browser_owned_actions() {
        let settings = BrowserSettings {
            theme: Theme::Light,
            language: "en".into(),
            accent_color: "#5dbb9b".into(),
            sidebar_enabled: false,
            auto_suspend_enabled: true,
            side_panel_width: 460,
            ..Default::default()
        };
        let html = settings_page_html(&settings);
        assert!(html.contains("Настройки"));
        assert!(html.contains("settings/set/theme/light"));
        assert!(html.contains("settings/set/language/en"));
        assert!(html.contains("settings/set/accent/5dbb9b"));
        assert!(html.contains("settings/set/sidebar/1"));
        assert!(html.contains("settings/set/auto-suspend/0"));
        assert!(html.contains("settings/set/side-panel-width/460"));
        assert!(html.contains("settings/set/auto-suspend-minutes/30"));
        assert!(!html.contains("javascript:"));
    }

    #[test]
    fn start_page_renders_bookmarks_and_recent_history_as_escaped_links() {
        let mut library = BrowserLibrary::default();
        library
            .bookmarks
            .add(Bookmark {
                id: "bookmark_one".into(),
                title: "<b>Saved & useful</b>".into(),
                url: "https://example.com/?a=1&b=2".into(),
                folder: None,
            })
            .unwrap();
        library
            .history
            .record("https://recent.example/", "Recent page", 10)
            .unwrap();

        let html = start_page_html(&library, true, &BrowserSettings::default());
        assert!(html.contains("href=\"https://example.com/?a=1&amp;b=2\""));
        assert!(html.contains("&lt;b&gt;Saved &amp; useful&lt;/b&gt;"));
        assert!(html.contains("Recent page"));
        assert!(html.contains("href=\"https://recent.example/\""));
    }

    #[test]
    fn anonymous_start_page_keeps_bookmarks_but_hides_regular_history() {
        let mut library = BrowserLibrary::default();
        library
            .bookmarks
            .add(Bookmark {
                id: "bookmark_one".into(),
                title: "Saved".into(),
                url: "https://example.com/".into(),
                folder: None,
            })
            .unwrap();
        library
            .history
            .record("https://private.example/", "Regular history", 10)
            .unwrap();

        let html = start_page_html(&library, false, &BrowserSettings::default());
        assert!(html.contains("Saved"));
        assert!(html.contains("История скрыта в анонимной вкладке."));
        assert!(!html.contains("Regular history"));
        assert!(!html.contains("private.example"));
    }

    #[test]
    fn downloads_page_exposes_pause_resume_cancel_only_for_active_transfers() {
        let active = DownloadRecord {
            id: "download_active".into(),
            url: "https://example.com/active.zip".into(),
            file_name: "active.zip".into(),
            received_bytes: 10,
            total_bytes: Some(100),
            status: DownloadStatus::InProgress,
        };
        let paused = DownloadRecord {
            id: "download_paused".into(),
            status: DownloadStatus::Paused,
            ..active.clone()
        };
        let completed = DownloadRecord {
            id: "download_completed".into(),
            status: DownloadStatus::Completed,
            ..active.clone()
        };

        let active_html = render_download(&active);
        assert!(active_html.contains("downloads/pause/download_active"));
        assert!(active_html.contains("downloads/cancel/download_active"));
        assert!(!active_html.contains("downloads/resume/"));

        let paused_html = render_download(&paused);
        assert!(paused_html.contains("downloads/resume/download_paused"));
        assert!(paused_html.contains("downloads/cancel/download_paused"));
        assert!(paused_html.contains("Приостановлено"));

        let completed_html = render_download(&completed);
        assert!(completed_html.contains("downloads/open/download_completed"));
        assert!(!completed_html.contains("downloads/pause/"));
        assert!(!completed_html.contains("downloads/resume/"));
        assert!(!completed_html.contains("downloads/cancel/"));
    }

    #[test]
    fn downloads_page_renders_safe_names_status_and_progress() {
        let downloads = vec![DownloadRecord {
            id: "download_one".into(),
            url: "https://example.com/report?name=<unsafe>".into(),
            file_name: "<report>.pdf".into(),
            received_bytes: 512,
            total_bytes: Some(1024),
            status: DownloadStatus::InProgress,
        }];
        let html = downloads_page_html(&downloads, true);
        assert!(html.contains("&lt;report&gt;.pdf"));
        assert!(html.contains("https://example.com/report?name=&lt;unsafe&gt;"));
        assert!(html.contains("Загружается"));
        assert!(html.contains("value=\"50\""));
        assert!(html.contains("512 Б / 1.0 КБ"));
    }

    #[test]
    fn history_entry_and_bookmark_removal_markup_uses_valid_html_quotes() {
        let entry = HistoryEntry {
            url: "https://example.com/".into(),
            title: "Example".into(),
            visited_at: 1,
        };
        let row = render_history_entry(&entry);
        assert!(row.contains("<article class=\"row\">"));
        assert!(row.contains("<a class=\"remove\" href=\"https://session-browser.invalid/history/remove/"));

        let bookmark = Bookmark {
            id: "bookmark_one".into(),
            title: "Example".into(),
            url: "https://example.com/".into(),
            folder: None,
        };
        let row = render_bookmark(&bookmark, true, 0, 1);
        assert!(row.contains("<a class=\"remove\" href=\"https://session-browser.invalid/bookmarks/remove/bookmark_one\">"));
    }

    #[test]
    fn history_and_bookmark_pages_offer_only_safe_explicit_mutations() {
        let history = vec![HistoryEntry {
            url: "https://example.com/a?q=1&b=2".into(),
            title: "Example".into(),
            visited_at: 1_700_000_000,
        }];
        let history_html = history_page_html(&history, true);
        assert!(history_html.contains("history/clear/hour"));
        assert!(history_html.contains("history/remove/68747470733a2f2f6578616d706c652e636f6d2f613f713d3126623d32"));
        assert!(history_page_html(&history, false).contains("История скрыта"));
        assert!(!history_page_html(&history, false).contains("history/clear/"));

        let bookmarks = vec![Bookmark {
            id: "bookmark_one".into(),
            title: "Example".into(),
            url: "https://example.com/".into(),
            folder: None,
        }];
        assert!(bookmarks_page_html(&bookmarks, true).contains("bookmarks/remove/bookmark_one"));
        assert!(!bookmarks_page_html(&bookmarks, false).contains("bookmarks/remove/"));
    }

    #[test]
    fn history_page_has_live_search_and_json_export_only_for_regular_mode() {
        let history = vec![HistoryEntry {
            url: "https://example.com/".into(),
            title: "Example".into(),
            visited_at: 123,
        }];
        let regular = history_page_html(&history, true);
        assert!(regular.contains("history-filter"));
        assert!(regular.contains("export-history"));
        assert!(regular.contains("session-browser-history.json"));
        assert!(regular.contains("createObjectURL"));

        let private = history_page_html(&history, false);
        assert!(!private.contains("history-filter"));
        assert!(!private.contains("export-history"));
        assert!(!private.contains("example.com"));
    }

    #[test]
    fn history_page_escapes_urls_and_hides_regular_history_in_private_mode() {
        let history = vec![HistoryEntry {
            url: "https://example.com/?q=<unsafe>".into(),
            title: "<unsafe title>".into(),
            visited_at: 1_700_000_000,
        }];
        let regular = history_page_html(&history, true);
        assert!(regular.contains("&lt;unsafe title&gt;"));
        assert!(regular.contains("q=&lt;unsafe&gt;"));
        assert!(regular.contains("Посещено: 1700000000"));

        let private = history_page_html(&history, false);
        assert!(private.contains("История скрыта в анонимной вкладке."));
        assert!(!private.contains("example.com"));
        assert!(!private.contains("unsafe title"));
    }

    #[test]
    fn bookmarks_manager_renders_folder_names_and_safe_link_attributes() {
        let bookmarks = vec![Bookmark {
            id: "bookmark_one".into(),
            title: "<unsafe>".into(),
            url: "https://example.com/?a=1&b=2".into(),
            folder: Some("Work & home".into()),
        }];
        let html = bookmarks_page_html(&bookmarks, true);
        assert!(html.contains("&lt;unsafe&gt;"));
        assert!(html.contains("a=1&amp;b=2"));
        assert!(html.contains("Work &amp; home"));
    }

    #[test]
    fn downloads_page_offers_safe_record_cleanup_without_file_deletion_links() {
        let downloads = vec![
            DownloadRecord {
                id: "download_done".into(),
                url: "https://example.com/done.zip".into(),
                file_name: "done.zip".into(),
                received_bytes: 100,
                total_bytes: Some(100),
                status: DownloadStatus::Completed,
            },
            DownloadRecord {
                id: "download_active".into(),
                url: "https://example.com/active.zip".into(),
                file_name: "active.zip".into(),
                received_bytes: 10,
                total_bytes: Some(100),
                status: DownloadStatus::InProgress,
            },
        ];
        let html = downloads_page_html(&downloads, true);
        assert!(html.contains("downloads/clear/finished"));
        assert!(html.contains("downloads/remove/download_done"));
        assert!(!html.contains("downloads/remove/download_active"));
        assert!(!html.contains("delete-file"));
    }

    #[test]
    fn completed_downloads_offer_open_and_reveal_actions_but_active_items_do_not() {
        let completed = DownloadRecord {
            id: "download_ready".into(),
            url: "https://example.com/file.zip".into(),
            file_name: "file.zip".into(),
            received_bytes: 100,
            total_bytes: Some(100),
            status: DownloadStatus::Completed,
        };
        let html = downloads_page_html(std::slice::from_ref(&completed), true);
        assert!(html.contains("https://session-browser.invalid/downloads/open/download_ready"));
        assert!(html.contains("https://session-browser.invalid/downloads/reveal/download_ready"));

        let mut active = completed;
        active.id = "download_active".into();
        active.status = DownloadStatus::InProgress;
        let html = downloads_page_html(&[active], true);
        assert!(!html.contains("/downloads/open/"));
        assert!(!html.contains("/downloads/reveal/"));
    }

    #[test]
    fn anonymous_downloads_page_never_renders_regular_profile_records() {
        let downloads = vec![DownloadRecord {
            id: "download_private".into(),
            url: "https://private.example/secret".into(),
            file_name: "secret.pdf".into(),
            received_bytes: 100,
            total_bytes: Some(100),
            status: DownloadStatus::Completed,
        }];
        let html = downloads_page_html(&downloads, false);
        assert!(html.contains("Загрузки скрыты в анонимной вкладке."));
        assert!(!html.contains("private.example"));
        assert!(!html.contains("secret.pdf"));
    }

    #[test]
    fn password_vault_page_never_renders_password_material_and_uses_post_forms() {
        let status = PasswordVaultStatus {
            configured: true,
            unlocked: true,
            count: Some(1),
            auto_lock_minutes: 10,
        };
        let entries = vec![PasswordVaultEntrySummary {
            id: "vault_0123456789abcdef01234567".to_owned(),
            origin: "https://example.com".to_owned(),
            title: "Example <Work>".to_owned(),
            username: "alice".to_owned(),
            created_at_unix_ms: 1,
            updated_at_unix_ms: 2,
        }];
        let html = password_vault_page_html(Some(&status), &entries, Some("Saved safely"));
        assert!(html.contains("method=\"post\""));
        assert!(html.contains("/vault/save"));
        assert!(html.contains("/vault/copy"));
        assert!(html.contains("Скопировать пароль"));
        assert!(html.contains("vault-generate-password"));
        assert!(html.contains("crypto.getRandomValues"));
        assert!(html.contains("vault-toggle-password"));
        assert!(html.contains("vault-filter"));
        assert!(html.contains("/vault/delete"));
        assert!(html.contains("Example &lt;Work&gt;"));
        assert!(html.contains("alice"));
        assert!(!html.contains("password=\""));
        assert!(!html.contains("not-in-page-secret"));
        assert!(html.contains("автоблокировка через 10 минут"));
        assert!(html.contains("30 секунд"));

        let private = password_vault_page_html(None, &entries, None);
        assert!(private.contains("Недоступно в анонимном режиме"));
        assert!(!private.contains("example.com"));
        assert!(!private.contains("alice"));
    }

    #[test]
    fn empty_library_has_helpful_placeholders() {
        let html = start_page_html(&BrowserLibrary::default(), true, &BrowserSettings::default());
        assert!(html.contains("Здесь появятся сохранённые страницы."));
        assert!(html.contains("Недавно открытых страниц пока нет."));
    }

    #[test]
    fn html_escaping_handles_all_attribute_and_text_delimiters() {
        assert_eq!(
            escape_html("<tag a='b' c=\"d\">&"),
            "&lt;tag a=&#39;b&#39; c=&quot;d&quot;&gt;&amp;"
        );
    }
}
