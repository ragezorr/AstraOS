use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopApp {
    pub desktop_id: String,
    pub name: String,
    pub exec: String,
    pub mime_types: Vec<String>,
    pub terminal: bool,
}

pub fn guess_mime_type(path: &Path) -> String {
    if path.is_dir() {
        return "inode/directory".to_owned();
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        return "application/x-compressed-tar".to_owned();
    }
    if name.ends_with(".tar.xz") || name.ends_with(".txz") {
        return "application/x-xz-compressed-tar".to_owned();
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match ext.as_str() {
        "txt" | "log" | "conf" | "cfg" | "ini" | "toml" | "yaml" | "yml" | "rs" | "py" | "sh"
        | "c" | "h" | "cpp" | "js" | "ts" | "css" | "csv" | "ftl" => "text/plain",
        "md" | "markdown" => "text/markdown",
        "html" | "htm" => "text/html",
        "json" => "application/json",
        "xml" => "application/xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "gif" => "image/gif",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "tar" => "application/x-tar",
        "gz" => "application/gzip",
        "xz" => "application/x-xz",
        "zst" => "application/zstd",
        "7z" => "application/x-7z-compressed",
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    }
    .to_owned()
}

pub fn default_application_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        dirs.push(PathBuf::from(xdg).join("applications"));
    } else if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        dirs.push(PathBuf::from(home).join(".local/share/applications"));
    }
    dirs.push(PathBuf::from("/usr/local/share/applications"));
    dirs.push(PathBuf::from("/usr/share/applications"));
    dirs
}

pub fn discover_apps_for_file(path: &Path, search_dirs: &[PathBuf]) -> Vec<DesktopApp> {
    let mime = guess_mime_type(path);
    let mut seen = HashSet::new();
    let mut apps = Vec::new();

    for dir in search_dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("desktop"))
            .collect();
        files.sort();
        for entry_path in files {
            let Some(id) = entry_path
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_owned)
            else {
                continue;
            };
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Some(app) = parse_desktop_entry(&entry_path, &id) {
                apps.push(app);
            }
        }
    }

    apps.sort_by(|a, b| {
        let a_match = app_matches_mime(a, &mime);
        let b_match = app_matches_mime(b, &mime);
        b_match
            .cmp(&a_match)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.desktop_id.cmp(&b.desktop_id))
    });
    apps
}

fn app_matches_mime(app: &DesktopApp, mime: &str) -> bool {
    let category = mime.split('/').next().unwrap_or("");
    app.mime_types.iter().any(|m| {
        m == mime
            || m.strip_suffix("/*")
                .is_some_and(|prefix| prefix == category)
    })
}

fn parse_desktop_entry(path: &Path, desktop_id: &str) -> Option<DesktopApp> {
    let text = fs::read_to_string(path).ok()?;
    let mut in_entry = false;
    let mut entry_type = String::new();
    let mut name = String::new();
    let mut exec = String::new();
    let mut mime_types = Vec::new();
    let mut terminal = false;
    let mut hidden = false;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            if line == "[Desktop Entry]" {
                in_entry = true;
                continue;
            } else if in_entry {
                break;
            }
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        match key {
            "Type" => entry_type = val.to_owned(),
            "Name" if name.is_empty() => name = val.to_owned(),
            "Exec" => exec = val.to_owned(),
            "Terminal" => terminal = val.eq_ignore_ascii_case("true"),
            "NoDisplay" | "Hidden" => {
                if val.eq_ignore_ascii_case("true") {
                    hidden = true;
                }
            }
            "MimeType" => {
                mime_types = val
                    .split(';')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect();
            }
            _ => {}
        }
    }

    if hidden || entry_type != "Application" || name.is_empty() || exec.is_empty() {
        return None;
    }

    Some(DesktopApp {
        desktop_id: desktop_id.to_owned(),
        name,
        exec,
        mime_types,
        terminal,
    })
}

pub fn build_desktop_exec_command(
    exec: &str,
    file: &Path,
    terminal: bool,
) -> Option<(String, Vec<String>)> {
    let tokens = split_exec_tokens(exec);
    let prog = tokens.first()?.clone();
    let file_str = file.to_string_lossy().into_owned();
    let mut args = Vec::new();
    let mut replaced_file = false;

    for token in tokens.into_iter().skip(1) {
        match token.as_str() {
            "%f" | "%F" | "%u" | "%U" => {
                args.push(file_str.clone());
                replaced_file = true;
            }
            "%i" | "%c" | "%k" | "%d" | "%D" | "%n" | "%N" | "%v" | "%m" => {}
            _ => {
                let mut expanded = token.clone();
                for code in ["%f", "%F", "%u", "%U"] {
                    if expanded.contains(code) {
                        expanded = expanded.replace(code, &file_str);
                        replaced_file = true;
                    }
                }
                expanded = expanded.replace("%%", "%");
                if !expanded.is_empty() {
                    args.push(expanded);
                }
            }
        }
    }
    if !replaced_file {
        args.push(file_str);
    }

    if terminal {
        let mut wrapped = Vec::with_capacity(args.len() + 2);
        wrapped.push("-e".to_owned());
        wrapped.push(prog);
        wrapped.extend(args);
        Some(("astra-terminal".to_owned(), wrapped))
    } else {
        Some((prog, args))
    }
}

fn split_exec_tokens(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut in_quotes = false;
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_quotes {
            match ch {
                '"' => in_quotes = false,
                '\\' => {
                    if let Some(&next) = chars.peek()
                        && matches!(next, '"' | '`' | '$' | '\\')
                    {
                        current.push(chars.next().unwrap());
                    } else {
                        current.push('\\');
                    }
                }
                other => current.push(other),
            }
        } else {
            match ch {
                c if c.is_whitespace() => {
                    if in_token {
                        tokens.push(std::mem::take(&mut current));
                        in_token = false;
                    }
                }
                '"' => {
                    in_quotes = true;
                    in_token = true;
                }
                '\\' => {
                    in_token = true;
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                }
                other => {
                    in_token = true;
                    current.push(other);
                }
            }
        }
    }
    if in_token {
        tokens.push(current);
    }
    tokens
}

pub fn launch_with_desktop_app(app: &DesktopApp, file: &Path) -> Result<(), String> {
    let (prog, args) = build_desktop_exec_command(&app.exec, file, app.terminal)
        .ok_or_else(|| "invalid desktop Exec line".to_owned())?;
    Command::new(&prog)
        .args(&args)
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("{prog}: {err}"))
}

pub fn set_default_desktop_app(desktop_id: &str, mime: &str) -> Result<(), String> {
    let out = Command::new("xdg-mime")
        .args(["default", desktop_id, mime])
        .output()
        .map_err(|err| format!("xdg-mime: {err}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        Err(if msg.is_empty() {
            "xdg-mime failed".to_owned()
        } else {
            msg
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_and_ranks_matching_mime_apps_first() {
        let tmp = tempfile::tempdir().unwrap();
        let user_dir = tmp.path().join("user");
        let sys_dir = tmp.path().join("sys");
        fs::create_dir_all(&user_dir).unwrap();
        fs::create_dir_all(&sys_dir).unwrap();

        fs::write(
            sys_dir.join("viewer.desktop"),
            "[Desktop Entry]\nType=Application\nName=Image Viewer\nExec=viewer %f\nMimeType=image/png;image/jpeg;\n",
        )
        .unwrap();
        fs::write(
            sys_dir.join("editor.desktop"),
            "[Desktop Entry]\nType=Application\nName=Alpha Editor\nExec=editor %F\nMimeType=text/plain;\n",
        )
        .unwrap();
        fs::write(
            sys_dir.join("hidden.desktop"),
            "[Desktop Entry]\nType=Application\nName=Hidden Tool\nNoDisplay=true\nExec=hidden %f\n",
        )
        .unwrap();

        let png = tmp.path().join("shot.png");
        let apps = discover_apps_for_file(&png, &[user_dir, sys_dir]);
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].desktop_id, "viewer.desktop");
        assert_eq!(apps[1].desktop_id, "editor.desktop");
    }

    #[test]
    fn parses_exec_with_quotes_spaces_and_field_codes_without_shell() {
        let file = Path::new("/tmp/my docs/note; rm -rf.txt");
        let (prog, args) =
            build_desktop_exec_command("\"/usr/bin/my editor\" --new-window %U", file, false)
                .unwrap();
        assert_eq!(prog, "/usr/bin/my editor");
        assert_eq!(args, vec!["--new-window", "/tmp/my docs/note; rm -rf.txt"]);

        let (tprog, targs) = build_desktop_exec_command("less %f", file, true).unwrap();
        assert_eq!(tprog, "astra-terminal");
        assert_eq!(targs, vec!["-e", "less", "/tmp/my docs/note; rm -rf.txt"]);
    }
}
