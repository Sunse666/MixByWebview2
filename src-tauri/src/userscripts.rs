use serde::Serialize;
use std::path::Path;

/// One userscript after header parsing.
#[derive(Debug, Clone, Serialize)]
pub struct ScriptInfo {
    pub name: String,
    pub description: String,
    pub version: String,
    pub run_at: String,
    pub matches: Vec<String>,
    pub includes: Vec<String>,
    pub excludes: Vec<String>,
    pub path: String,
    /// Disabled scripts are listed but never injected.
    #[serde(default)]
    pub disabled: bool,
}

#[derive(Debug, Clone)]
pub struct Userscript {
    pub name: String,
    pub description: String,
    pub version: String,
    pub matches: Vec<String>,
    pub includes: Vec<String>,
    pub excludes: Vec<String>,
    /// "start", "end" or "idle"
    pub run_at: String,
    /// `@noframes`: skip subframes and run only in the top document.
    pub noframes: bool,
    pub code: String,
    pub path: String,
    /// Switched off by renaming the file to `.user.js.disabled`.
    ///
    /// It stays in the list - the page shows it as off and can rename it back - but it must not
    /// be injected. Measured before this field existed: a script named
    /// `probe.user.js.disabled` logged `(disabled)` at startup and then ran anyway, because the
    /// loader was handed every parsed script and had no way to tell.
    pub disabled: bool,
}

impl Userscript {
    pub fn info(&self) -> ScriptInfo {
        ScriptInfo {
            name: self.name.clone(),
            description: self.description.clone(),
            version: self.version.clone(),
            run_at: self.run_at.clone(),
            matches: self.matches.clone(),
            includes: self.includes.clone(),
            excludes: self.excludes.clone(),
            path: self.path.clone(),
            disabled: self.disabled,
        }
    }
}

pub fn scan(dir: &Path) -> Vec<Userscript> {
    let mut found = Vec::new();
    collect(dir, 0, &mut found);
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

fn collect(dir: &Path, depth: usize, out: &mut Vec<Userscript>) {
    if depth > 2 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, depth + 1, out);
            continue;
        }
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_string();
        let is_script = file_name.ends_with(".user.js") || file_name.ends_with(".user.js.disabled");
        if !is_script {
            continue;
        }

        match std::fs::read_to_string(&path) {
            Ok(source) => match parse(&source) {
                Some(mut script) => {
                    script.path = path.display().to_string();
                    script.disabled = file_name.ends_with(".user.js.disabled");
                    if script.disabled {
                        crate::logging::info(&format!("userscript {} (disabled)", script.name));
                        out.push(script);
                        continue;
                    }
                    crate::logging::info(&format!(
                        "userscript {} ({})",
                        script.name, script.run_at
                    ));
                    out.push(script);
                }
                None => crate::logging::warn(&format!(
                    "userscript without a header: {}",
                    path.display()
                )),
            },
            Err(err) => crate::logging::warn(&format!("cannot read {}: {err}", path.display())),
        }
    }
}

/// Turns the `@name` a script carries into a file name inside the scripts folder.
///
/// Windows forbids a handful of characters and trailing dots in a file name and reserves a
/// few device names even with an extension; anything left unusable falls back to
/// `userscript` instead of failing the save.
pub fn file_name_for(name: &str) -> String {
    let mut kept = String::new();
    for ch in name.chars() {
        if ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
            continue;
        }
        kept.push(ch);
    }
    let capped: String = kept.trim().chars().take(60).collect();
    let trimmed = capped
        .trim_end_matches(|ch: char| ch == '.' || ch.is_whitespace())
        .trim();
    let base = if trimmed.is_empty() {
        "userscript"
    } else {
        trimmed
    };
    let head = base
        .split('.')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_uppercase();
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if RESERVED.contains(&head.as_str()) {
        format!("_{base}.user.js")
    } else {
        format!("{base}.user.js")
    }
}

/// Picks a path in `dir` for a new script without overwriting an existing one.
///
/// A disabled script keeps its name by holding it with `.disabled` on the end, so it
/// counts as taken too: otherwise creating "Demo" again would silently produce a second
/// enabled copy of a script the reader had switched off.
pub fn new_script_path(dir: &Path, name: &str) -> std::path::PathBuf {
    let file_name = file_name_for(name);
    let taken = |path: &Path| path.exists() || path.with_extension("js.disabled").exists();
    let first = dir.join(&file_name);
    if !taken(&first) {
        return first;
    }
    let stem = file_name.trim_end_matches(".user.js");
    let mut index = 2;
    loop {
        let candidate = dir.join(format!("{stem}-{index}.user.js"));
        if !taken(&candidate) {
            return candidate;
        }
        index += 1;
    }
}

/// A per-run secret handed to the userscript loader.
///
/// `gm_fetch` is reachable from remote pages, and any script on such a page can call it.
/// Only the userscript sandbox ever receives this value, and the command refuses anything
/// that cannot present it, so a plain page cannot turn the app into a cross-origin proxy.
pub fn new_token() -> String {
    use md5::{Digest, Md5};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let seed = format!("{nanos}-{}-{seq}-{:p}", std::process::id(), &COUNTER);
    let digest = Md5::digest(seed.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Reads the "// ==UserScript==" block. Unknown keys are ignored on purpose.
pub fn parse(source: &str) -> Option<Userscript> {
    let mut in_header = false;
    let mut saw_header = false;
    let mut name = String::new();
    let mut description = String::new();
    let mut version = String::new();
    let mut matches = Vec::new();
    let mut includes = Vec::new();
    let mut excludes = Vec::new();
    let mut run_at = "end".to_string();
    let mut noframes = false;

    for line in source.lines().take(200) {
        let trimmed = line.trim();
        if trimmed.starts_with("// ==UserScript==") {
            in_header = true;
            saw_header = true;
            continue;
        }
        if trimmed.starts_with("// ==/UserScript==") {
            break;
        }
        if !in_header {
            continue;
        }

        let Some(rest) = trimmed.strip_prefix("//") else {
            continue;
        };
        let rest = rest.trim();
        // A flag directive has no value after it, so it must not fall through the key/value split.
        if rest == "@noframes" {
            noframes = true;
            continue;
        }
        let Some((key, value)) = rest.split_once(char::is_whitespace) else {
            continue;
        };
        let value = value.trim();
        match key {
            "@name" => name = value.to_string(),
            "@description" => description = value.to_string(),
            "@version" => version = value.to_string(),
            "@match" => matches.push(value.to_string()),
            "@include" => includes.push(value.to_string()),
            "@exclude" => excludes.push(value.to_string()),
            "@run-at" => {
                run_at = match value {
                    "document-start" => "start".to_string(),
                    "document-idle" => "idle".to_string(),
                    _ => "end".to_string(),
                }
            }
            _ => {}
        }
    }

    if !saw_header || (matches.is_empty() && includes.is_empty()) {
        return None;
    }

    Some(Userscript {
        name: if name.is_empty() {
            "userscript".to_string()
        } else {
            name
        },
        description,
        version,
        matches,
        includes,
        excludes,
        run_at,
        noframes,
        code: source.to_string(),
        path: String::new(),
        // The file name is the only thing that says so, and `parse` is handed the text.
        disabled: false,
    })
}

/// Compiles @match / @include patterns into regular expressions tested in the page.
pub fn compiled_patterns(script: &Userscript) -> (Vec<String>, Vec<String>) {
    let mut allow = Vec::new();
    for pattern in script.matches.iter() {
        if let Some(regex) = match_to_regex(pattern) {
            allow.push(regex);
        }
    }
    for pattern in script.includes.iter() {
        allow.push(glob_to_regex(pattern));
    }
    let deny = script.excludes.iter().map(|p| glob_to_regex(p)).collect();
    (allow, deny)
}

pub fn match_to_regex(pattern: &str) -> Option<String> {
    let pattern = pattern.trim();
    if pattern == "<all_urls>" {
        return Some(r"^(?:https?|file|ftp)://".to_string());
    }

    let (scheme, rest) = pattern.split_once("://")?;
    let scheme_regex = match scheme {
        "*" => "(?:https?)".to_string(),
        other => regex::escape_component(other),
    };

    let (host, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/*"),
    };
    // Ports never take part in the comparison, and `localhost:*` is a common way to spell
    // "any port" anyway; drop the suffix and allow an optional port after the host instead.
    let host = host.strip_suffix(":*").unwrap_or(host);

    // `[^/]+` for the any-host pattern already swallows a `:port`; an exact or wildcard
    // domain has to allow one explicitly, because the pattern itself never names a port.
    let (host_regex, port) = if host == "*" {
        ("[^/]+".to_string(), "")
    } else if let Some(domain) = host.strip_prefix("*.") {
        let dot = r"\.";
        (
            format!("(?:[^/]+{dot})?{}", regex::escape_component(domain)),
            "(?::[0-9]+)?",
        )
    } else {
        (regex::escape_component(host), "(?::[0-9]+)?")
    };

    Some(format!(
        "^{scheme_regex}://{host_regex}{port}{}$",
        glob_fragment(path)
    ))
}

/// Anchored version, used for @include / @exclude.
pub fn glob_to_regex(pattern: &str) -> String {
    format!("^{}$", glob_fragment(pattern))
}

/// Unanchored fragment, so @match can stitch scheme + host + path together.
pub fn glob_fragment(pattern: &str) -> String {
    let mut out = String::new();
    for ch in pattern.chars() {
        match ch {
            '*' => out.push_str(".*"),
            '.' => out.push_str("\\."),
            '/' => out.push('/'),
            '(' | ')' | '[' | ']' | '{' | '}' | '+' | '?' | '|' | '^' | '$' | '\\' => {
                out.push('\\');
                out.push(ch);
            }
            other => out.push(other),
        }
    }
    out
}

mod regex {
    pub fn escape_component(input: &str) -> String {
        let mut out = String::with_capacity(input.len());
        for ch in input.chars() {
            if matches!(
                ch,
                '.' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|' | '^' | '$' | '\\'
            ) {
                out.push('\\');
            }
            out.push(ch);
        }
        out
    }
}

/// A single init script that carries every userscript and matches them in page.
///
/// `token` is the per-run secret from [`new_token`], embedded in `GM_xmlhttpRequest`.
pub fn loader_js(scripts: &[Userscript], token: &str) -> String {
    // Nothing to inject when every script is switched off: an empty loader would still run and
    // set its marker on every page for no reason.
    if scripts.iter().all(|script| script.disabled) {
        return String::new();
    }

    let entries: Vec<serde_json::Value> = scripts
        .iter()
        // A disabled script is listed but never injected. Its file is still there with a
        // `.disabled` suffix, and running it anyway was the fault this filter fixes - measured:
        // a script named `probe.user.js.disabled` logged `(disabled)` and then ran.
        .filter(|script| !script.disabled)
        .map(|script| {
            let (allow, deny) = compiled_patterns(script);
            serde_json::json!({
                "name": script.name,
                "description": script.description,
                "version": script.version,
                "allow": allow,
                "deny": deny,
                "matches": script.matches,
                "includes": script.includes,
                "excludes": script.excludes,
                // Three timings the loader matches: start, end and idle. Passing the name
                // instead of booleans keeps the payload readable and leaves room for idle
                // without another flag.
                "at": script.run_at,
                "noframes": script.noframes,
                "code": script.code,
            })
        })
        .collect();

    let json = serde_json::to_string(&entries).unwrap_or_else(|_| "[]".into());
    let token_json = serde_json::to_string(token).unwrap_or_else(|_| "\"\"".into());
    let version = env!("CARGO_PKG_VERSION");

    format!(
        r#"
(function () {{
  if (window.__mixUS) return;
  window.__mixUS = true;

  var SCRIPTS = {json};
  var href = location.href;

  var hits = function (script) {{
    var allow = script.allow.some(function (source) {{ return new RegExp(source).test(href); }});
    if (!allow) return false;
    return !script.deny.some(function (source) {{ return new RegExp(source).test(href); }});
  }};

  // Minimal GM_* subset backed by prefixed localStorage.
  var gm = function (name) {{
    var prefix = "__mix_gm__" + name + "__";
    return {{
      get: function (key, fallback) {{
        var raw = localStorage.getItem(prefix + key);
        if (raw === null) return fallback;
        try {{ return JSON.parse(raw); }} catch (error) {{ return fallback; }}
      }},
      set: function (key, value) {{
        try {{ localStorage.setItem(prefix + key, JSON.stringify(value)); }} catch (error) {{}}
      }},
      del: function (key) {{
        try {{ localStorage.removeItem(prefix + key); }} catch (error) {{}}
      }},
      keys: function () {{
        var names = [];
        try {{
          for (var i = 0; i < localStorage.length; i += 1) {{
            var found = localStorage.key(i);
            if (found && found.indexOf(prefix) === 0) names.push(found.slice(prefix.length));
          }}
        }} catch (error) {{}}
        return names;
      }}
    }};
  }};

  var addStyle = function (css) {{
    var style = document.createElement("style");
    style.textContent = String(css || "");
    var put = function () {{
      var parent = document.head || document.documentElement;
      if (parent) parent.appendChild(style);
    }};
    if (document.head || document.documentElement) put();
    else document.addEventListener("DOMContentLoaded", put);
    return style;
  }};

  // GM_registerMenuCommand entries, shown in the browser's page context menu.
  var MENU = [];
  var registerMenu = function (caption, run) {{
    if (typeof run !== "function") return 0;
    var id = MENU.length ? MENU[MENU.length - 1].id + 1 : 1;
    MENU.push({{ id: id, caption: String(caption || "userscript"), run: run }});
    return id;
  }};
  var unregisterMenu = function (id) {{
    for (var i = 0; i < MENU.length; i += 1) {{
      if (MENU[i].id === id) {{
        MENU.splice(i, 1);
        return;
      }}
    }}
  }};

  var GM_TOKEN = {token_json};
  var gmNextId = 1;
  var gmAbortRequest = function (id) {{
    try {{
      if (window.__TAURI_INTERNALS__ && window.__TAURI_INTERNALS__.invoke) {{
        window.__TAURI_INTERNALS__.invoke("gm_abort", {{ token: GM_TOKEN, id: id }}).catch(function () {{}});
      }}
    }} catch (error) {{}}
  }};

  // GM_xmlhttpRequest borrows the app's HTTP client, because a page cannot read another
  // origin's response. The token keeps this closed to plain page scripts.
  var gmRequest = function (options) {{
    var details = options || {{}};
    var id = gmNextId++;
    var url = String(details.url || "");
    var settled = false;
    var fire = function (name, value) {{
      if (typeof details[name] !== "function") return;
      try {{
        details[name](value);
      }} catch (error) {{
        console.warn("[mix] GM_xmlhttpRequest " + name + " failed:", error);
      }}
    }};
    var failure = function (code, message) {{
      return {{
        readyState: 4, status: 0, statusText: "", responseHeaders: "",
        responseText: "", finalUrl: url, error: message, errorCode: code
      }};
    }};
    var handle = {{ abort: function () {{
      if (settled) return;
      settled = true;
      // The backend is told as well, so the transfer stops instead of running to the end
      // with nobody left to hear the answer.
      gmAbortRequest(id);
      setTimeout(function () {{
        var value = failure("aborted", "aborted");
        fire("onabort", value);
        fire("onloadend", value);
      }}, 0);
    }} }};
    if (!(window.__TAURI_INTERNALS__ && window.__TAURI_INTERNALS__.invoke)) {{
      setTimeout(function () {{
        if (settled) return;
        settled = true;
        var value = failure("unavailable", "GM_xmlhttpRequest is not available here");
        fire("onerror", value);
        fire("onloadend", value);
      }}, 0);
      return handle;
    }}
    var headers = {{}};
    if (details.headers && typeof details.headers === "object") {{
      Object.keys(details.headers).forEach(function (key) {{ headers[key] = String(details.headers[key]); }});
    }}
    var body = details.data;
    if (body === undefined || body === null) {{
      body = null;
    }} else if (typeof body !== "string") {{
      body = typeof body === "object" ? JSON.stringify(body) : String(body);
    }}
    if (body !== null && !headers["Content-Type"] && !headers["content-type"]) {{
      headers["Content-Type"] = "application/x-www-form-urlencoded";
    }}
    var timeout = Number(details.timeout);
    var progress = null;
    if (typeof details.onprogress === "function") {{
      try {{
        var ChannelCtor = window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.Channel;
        if (ChannelCtor) {{
          progress = new ChannelCtor();
          progress.onmessage = function (message) {{
            if (settled) return;
            var known = typeof message.total === "number";
            fire("onprogress", {{
              readyState: 3,
              status: 0,
              statusText: "",
              responseHeaders: "",
              responseText: "",
              finalUrl: url,
              lengthComputable: known,
              loaded: Number(message.loaded) || 0,
              total: known ? message.total : 0
            }});
          }};
        }}
      }} catch (error) {{
        progress = null;
      }}
    }}
    window.__TAURI_INTERNALS__.invoke("gm_fetch", {{
      token: GM_TOKEN,
      request: {{
        id: id,
        method: String(details.method || "GET").toUpperCase(),
        url: url,
        headers: headers,
        body: body,
        timeout: timeout > 0 ? Math.floor(timeout) : null,
        onProgress: progress || undefined
      }}
    }}).then(function (response) {{
      if (settled) return;
      settled = true;
      var result = {{
        readyState: 4,
        status: response.status,
        statusText: response.statusText || "",
        responseHeaders: response.headers || "",
        responseText: response.text || "",
        finalUrl: response.finalUrl || url
      }};
      if (details.responseType === "json") {{
        try {{ result.response = JSON.parse(result.responseText); }}
        catch (error) {{ result.response = null; }}
      }} else {{
        result.response = result.responseText;
      }}
      fire("onload", result);
      fire("onloadend", result);
    }}).catch(function (error) {{
      if (settled) return;
      settled = true;
      var code = (error && error.code) || "network";
      var detail = (error && (error.message || error.code)) || String(error);
      var value = failure(code, String(detail));
      fire(code === "timeout" ? "ontimeout" : "onerror", value);
      fire("onloadend", value);
    }});
    return handle;
  }};

  var runOne = function (script) {{
    var store = gm(script.name);
    var sandbox = {{
      GM_getValue: store.get,
      GM_setValue: store.set,
      GM_deleteValue: store.del,
      GM_listValues: store.keys,
      GM_addStyle: addStyle,
      GM_registerMenuCommand: registerMenu,
      GM_unregisterMenuCommand: unregisterMenu,
      GM_xmlhttpRequest: gmRequest,
      GM_info: {{
        scriptHandler: "Mix",
        version: "{version}",
        script: {{
          name: script.name,
          description: script.description,
          version: script.version,
          matches: script.matches,
          includes: script.includes,
          excludes: script.excludes,
          runAt: script.at,
          noframes: script.noframes
        }}
      }},
      unsafeWindow: window
    }};
    try {{
      new Function(
        "GM_getValue",
        "GM_setValue",
        "GM_deleteValue",
        "GM_listValues",
        "GM_addStyle",
        "GM_registerMenuCommand",
        "GM_unregisterMenuCommand",
        "GM_xmlhttpRequest",
        "GM_info",
        "unsafeWindow",
        script.code
      )(
        sandbox.GM_getValue,
        sandbox.GM_setValue,
        sandbox.GM_deleteValue,
        sandbox.GM_listValues,
        sandbox.GM_addStyle,
        sandbox.GM_registerMenuCommand,
        sandbox.GM_unregisterMenuCommand,
        sandbox.GM_xmlhttpRequest,
        sandbox.GM_info,
        sandbox.unsafeWindow
      );
    }} catch (error) {{
      console.warn("[mix] userscript failed:", script.name, error);
      // A page has no console the reader can open, so the reason goes to mix.log as well.
      try {{
        if (window.__TAURI_INTERNALS__ && window.__TAURI_INTERNALS__.invoke) {{
          window.__TAURI_INTERNALS__.invoke("ui_log", {{
            message: "userscript failed: " + script.name + ": " + String((error && error.message) || error)
          }}).catch(function () {{}});
        }}
      }} catch (ignored) {{}}
    }}
  }};

  // Only the top document owns the menu: a subframe's callbacks belong to that frame, and
  // the context menu opened on the top page would run them against the wrong window.
  if (window.top === window.self) {{
    window.__mixScriptMenu = {{
      list: function () {{
        return MENU.map(function (item) {{ return item.caption; }});
      }},
      run: function (index) {{
        var item = MENU[index];
        if (!item) return;
        try {{
          item.run();
        }} catch (error) {{
          console.warn("[mix] userscript menu failed:", item.caption, error);
          try {{
            if (window.__TAURI_INTERNALS__ && window.__TAURI_INTERNALS__.invoke) {{
              window.__TAURI_INTERNALS__.invoke("ui_log", {{
                message: "userscript menu failed: " + item.caption + ": " + String((error && error.message) || error)
              }}).catch(function () {{}});
            }}
          }} catch (ignored) {{}}
        }}
      }}
    }};
  }}

  var run = function (at) {{
    SCRIPTS.forEach(function (script) {{
      if (script.at !== at) return;
      if (script.noframes && window.top !== window.self) return;
      if (hits(script)) runOne(script);
    }});
  }};

  var runIdle = function () {{
    if (window.requestIdleCallback) {{
      window.requestIdleCallback(function () {{ run("idle"); }});
    }} else {{
      setTimeout(function () {{ run("idle"); }}, 1);
    }}
  }};

  var afterDom = function () {{
    run("end");
    if (document.readyState === "complete") {{
      runIdle();
    }} else {{
      window.addEventListener("load", runIdle, {{ once: true }});
    }}
  }};

  run("start");
  if (document.readyState === "loading") {{
    document.addEventListener("DOMContentLoaded", afterDom);
  }} else {{
    afterDom();
  }}
}})();
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPT: &str = "// ==UserScript==\n// @name  Demo\n// @match    https://example.com/*\n// @run-at  document-start\n// ==/UserScript==\nconsole.log(1);\n";

    #[test]
    fn parses_the_header() {
        let script = parse(SCRIPT).expect("parse");
        assert_eq!(script.name, "Demo");
        assert_eq!(script.run_at, "start");
        assert_eq!(script.matches, vec!["https://example.com/*"]);
    }

    #[test]
    fn rejects_scripts_without_patterns() {
        assert!(parse("// ==UserScript==\n// @name x\n// ==/UserScript==\n").is_none());
        assert!(parse("console.log(1)").is_none());
    }

    #[test]
    fn all_urls_matches_any_scheme() {
        let regex = match_to_regex("<all_urls>").expect("regex");
        assert!(regex.starts_with("^(?:https?|file|ftp)://"));
    }

    #[test]
    fn wildcard_subdomain_covers_the_bare_domain() {
        let regex = match_to_regex("*://*.example.com/*").expect("regex");
        assert!(regex.contains("(?:[^/]+\\.)?example\\.com"), "got {regex}");
    }

    #[test]
    fn patterns_are_anchored() {
        let regex = match_to_regex("https://example.com/path/*").expect("regex");
        assert!(regex.starts_with('^') && regex.ends_with('$'));
    }

    #[test]
    fn match_regex_has_no_inner_anchors() {
        let fragment = glob_fragment("/*");
        assert!(!fragment.contains('^') && !fragment.contains('$'));

        assert_eq!(
            match_to_regex("*://*/*").unwrap(),
            "^(?:https?)://[^/]+/.*$"
        );
        let site = match_to_regex("https://example.com/docs/*").unwrap();
        assert!(site.starts_with("^https://example"), "got {site}");
        assert!(site.ends_with("/docs/.*$"), "got {site}");
    }

    #[test]
    fn a_match_pattern_ignores_the_port() {
        // Match patterns and @include globs match the host regardless of port, and a trailing
        // `:*` must not be read as a literal part of the host.
        assert_eq!(
            match_to_regex("https://example.com/*").unwrap(),
            r"^https://example\.com(?::[0-9]+)?/.*$"
        );
        assert_eq!(
            match_to_regex("*://localhost:*/*").unwrap(),
            r"^(?:https?)://localhost(?::[0-9]+)?/.*$"
        );
        assert_eq!(
            match_to_regex("*://*.example.com/*").unwrap(),
            r"^(?:https?)://(?:[^/]+\.)?example\.com(?::[0-9]+)?/.*$"
        );
    }

    #[test]
    fn loader_is_empty_without_scripts() {
        assert!(loader_js(&[], "tok").is_empty());
    }

    #[test]
    fn a_disabled_script_is_listed_but_not_injected() {
        // Measured before this: a file named `probe.user.js.disabled` logged `(disabled)` at
        // startup and then ran anyway on every matching page, because `loader_js` was handed
        // every parsed script and had no way to tell which were switched off.
        let mut script = parse(SCRIPT).expect("parse");
        script.disabled = true;
        let loader = loader_js(&[script], "tok");
        assert!(
            loader.is_empty(),
            "a loader with nothing enabled must not be injected at all"
        );

        // One enabled script and one disabled: only the enabled one may appear in the payload.
        let mut off = parse(SCRIPT).expect("parse");
        off.disabled = true;
        off.name = "Switched Off".to_string();
        let mut on = parse(SCRIPT).expect("parse");
        on.name = "Switched On".to_string();
        let loader = loader_js(&[off, on], "tok");
        assert!(
            loader.contains("Switched On"),
            "the enabled one must be there"
        );
        assert!(
            !loader.contains("Switched Off"),
            "the disabled one must not be: {loader}"
        );
    }

    #[test]
    fn a_noframes_script_stays_out_of_subframes() {
        let source = "// ==UserScript==\n// @name  Top Only\n// @match https://example.com/*\n// @noframes\n// ==/UserScript==\n";
        let script = parse(source).expect("parse");
        assert!(script.noframes);
        assert_eq!(
            script.run_at, "end",
            "the flag line must not stop the header"
        );
        let loader = loader_js(&[script], "tok");
        assert!(loader.contains("\"noframes\":true"), "{loader}");
        assert!(loader.contains("window.top !== window.self"), "{loader}");
        assert!(
            !parse(SCRIPT).expect("parse").noframes,
            "absent flag is false"
        );
    }

    #[test]
    fn gm_helpers_are_passed_to_scripts() {
        let loader = loader_js(&[parse(SCRIPT).expect("parse")], "tok");
        for name in [
            "GM_getValue",
            "GM_setValue",
            "GM_deleteValue",
            "GM_listValues",
            "GM_addStyle",
            "style.textContent",
            "removeItem",
            "localStorage.key",
        ] {
            assert!(loader.contains(name), "loader is missing {name}");
        }
    }

    #[test]
    fn gm_info_carries_the_script_metadata() {
        let source = "// ==UserScript==\n// @name Info\n// @description  Demo desc\n// @version 2.0\n// @match https://example.com/*\n// @include https://example.org/*\n// @exclude https://example.com/private/*\n// ==/UserScript==\n";
        let loader = loader_js(&[parse(source).expect("parse")], "tok");
        for needle in [
            "\"description\":\"Demo desc\"",
            "\"version\":\"2.0\"",
            "\"matches\":[\"https://example.com/*\"]",
            "\"includes\":[\"https://example.org/*\"]",
            "\"excludes\":[\"https://example.com/private/*\"]",
            "scriptHandler: \"Mix\"",
            &format!("version: \"{}\"", env!("CARGO_PKG_VERSION")),
            "runAt: script.at",
        ] {
            assert!(loader.contains(needle), "loader is missing {needle}");
        }
    }

    #[test]
    fn document_idle_is_its_own_timing() {
        let idle = "// ==UserScript==\n// @name  Lazy\n// @match https://example.com/*\n// @run-at document-idle\n// ==/UserScript==\n";
        assert_eq!(parse(idle).expect("parse").run_at, "idle");
        let end = "// ==UserScript==\n// @name  Late\n// @match https://example.com/*\n// @run-at document-end\n// ==/UserScript==\n";
        assert_eq!(parse(end).expect("parse").run_at, "end");
        let loader = loader_js(
            &[parse(idle).expect("parse"), parse(end).expect("parse")],
            "tok",
        );
        assert!(loader.contains("\"at\":\"idle\""), "{loader}");
        assert!(loader.contains("\"at\":\"end\""), "{loader}");
        assert!(loader.contains("requestIdleCallback"), "{loader}");
    }

    #[test]
    fn a_script_failure_is_reported_to_the_log() {
        let loader = loader_js(&[parse(SCRIPT).expect("parse")], "tok");
        assert!(loader.contains("userscript failed: "), "{loader}");
        assert!(loader.contains("ui_log"), "{loader}");
    }

    #[test]
    fn menu_commands_are_registered_and_runnable() {
        let loader = loader_js(&[parse(SCRIPT).expect("parse")], "tok");
        for needle in [
            "GM_registerMenuCommand",
            "GM_unregisterMenuCommand",
            "window.__mixScriptMenu",
            "window.top === window.self",
            "userscript menu failed: ",
            "ui_log",
        ] {
            assert!(loader.contains(needle), "loader is missing {needle}");
        }
    }

    #[test]
    fn description_and_version_are_read_for_the_card() {
        let source = "// ==UserScript==\n// @name Full\n// @description  Does a thing\n// @version 1.2.3\n// @match https://example.com/*\n// ==/UserScript==\n";
        let script = parse(source).expect("parse");
        assert_eq!(script.description, "Does a thing");
        assert_eq!(script.version, "1.2.3");
        let info = script.info();
        assert_eq!(info.description, "Does a thing");
        assert_eq!(info.version, "1.2.3");
        let plain = parse(SCRIPT).expect("parse");
        assert!(plain.description.is_empty() && plain.version.is_empty());
    }

    #[test]
    fn include_patterns_travel_to_the_card() {
        // A script that only has @include has an empty @match list; the card still needs
        // something to show besides the timing.
        let source = "// ==UserScript==\n// @name Include Only\n// @include https://example.org/*\n// @exclude https://example.org/private/*\n// ==/UserScript==\n";
        let info = parse(source).expect("parse").info();
        assert!(info.matches.is_empty());
        assert_eq!(info.includes, vec!["https://example.org/*"]);
        assert_eq!(info.excludes, vec!["https://example.org/private/*"]);
    }

    #[test]
    fn a_script_name_becomes_a_safe_file_name() {
        assert_eq!(file_name_for("Demo"), "Demo.user.js");
        assert_eq!(file_name_for("a:b/c?*"), "abc.user.js");
        assert_eq!(file_name_for("  "), "userscript.user.js");
        assert_eq!(file_name_for("dots..."), "dots.user.js");
        assert_eq!(file_name_for("CON"), "_CON.user.js");
        let long = "x".repeat(80);
        assert_eq!(file_name_for(&long), format!("{}.user.js", "x".repeat(60)));
    }

    #[test]
    fn a_new_script_never_overwrites_an_existing_file() {
        let dir = std::env::temp_dir().join("mix-user-script-new-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        assert_eq!(new_script_path(&dir, "Demo"), dir.join("Demo.user.js"));
        std::fs::write(dir.join("Demo.user.js"), "").unwrap();
        assert_eq!(new_script_path(&dir, "Demo"), dir.join("Demo-2.user.js"));
        // A disabled script still owns the name.
        std::fs::write(dir.join("Demo-2.user.js.disabled"), "").unwrap();
        assert_eq!(new_script_path(&dir, "Demo"), dir.join("Demo-3.user.js"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gm_xmlhttp_request_is_passed_to_scripts() {
        let loader = loader_js(&[parse(SCRIPT).expect("parse")], "s3cret");
        for needle in [
            "GM_xmlhttpRequest",
            "GM_xmlhttpRequest: gmRequest",
            "\"s3cret\"",
            "invoke(\"gm_fetch\"",
            "invoke(\"gm_abort\"",
            "responseHeaders",
            "onloadend",
            "onerror",
            "onabort",
            "ontimeout",
            "onprogress",
            "core.Channel",
            "onProgress: progress || undefined",
            "lengthComputable",
            "timeout: timeout > 0 ? Math.floor(timeout) : null",
            "responseType === \"json\"",
        ] {
            assert!(loader.contains(needle), "loader is missing {needle}");
        }
    }

    #[test]
    fn a_fresh_token_is_long_and_unique() {
        let first = new_token();
        let second = new_token();
        assert_eq!(first.len(), 32, "md5 hex");
        assert!(first.chars().all(|ch| ch.is_ascii_hexdigit()));
        assert_ne!(first, second);
    }

    #[test]
    fn the_file_name_decides_who_is_disabled() {
        // `parse` sees only text, so the suffix has to be read where the name is known.
        let mut script = parse(SCRIPT).expect("parse");
        assert!(!script.disabled, "a parsed script starts enabled");
        script.disabled = true;
        assert!(script.info().disabled, "and the list reflects it");
    }
}
