use std::env;
use std::path::PathBuf;
use url::Url;

#[derive(Debug, Clone, Default)]
pub struct CliArgs {
    pub debug: bool,
    pub safe: bool,
    pub new_window: bool,
    pub read_only: bool,
    pub disable_gpu: bool,
    pub disable_spellcheck: bool,
    pub user_data_dir: Option<String>,
    pub help: bool,
    pub verbose: usize,
    pub version: bool,
    pub positional: Vec<String>,
}

fn file_uri_to_path(arg: &str) -> String {
    if !arg.starts_with("file://") {
        return arg.to_string();
    }
    if let Ok(url) = Url::parse(arg) {
        if let Ok(path) = url.to_file_path() {
            return path.to_string_lossy().to_string();
        }
    }
    arg.to_string()
}

pub fn parse_args<I>(args: I) -> CliArgs
where
    I: IntoIterator<Item = String>,
{
    let mut parsed = CliArgs::default();
    let mut iter = args.into_iter().peekable();
    while let Some(raw) = iter.next() {
        if raw == "--" {
            for rest in iter {
                parsed.positional.push(file_uri_to_path(&rest));
            }
            break;
        }
        if let Some(val) = raw.strip_prefix("--user-data-dir=") {
            parsed.user_data_dir = Some(val.to_string());
            continue;
        }
        match raw.as_str() {
            "--debug" => parsed.debug = true,
            "--safe" => parsed.safe = true,
            "--new-window" | "-n" => parsed.new_window = true,
            "--read-only" => parsed.read_only = true,
            "--disable-gpu" => parsed.disable_gpu = true,
            "--disable-spellcheck" => parsed.disable_spellcheck = true,
            "--user-data-dir" => {
                if let Some(val) = iter.next() {
                    parsed.user_data_dir = Some(val);
                }
            }
            "--help" | "-h" => parsed.help = true,
            "--verbose" | "-v" => parsed.verbose += 1,
            "--version" => parsed.version = true,
            _ if raw.starts_with("-vv") && raw.chars().skip(1).all(|c| c == 'v') => {
                parsed.verbose += raw.len() - 1;
            }
            _ if raw.starts_with("--") || raw.starts_with('-') => {
                // Permissive unknown flags ignored matching `arg(spec, { permissive: true })`.
            }
            _ => parsed.positional.push(file_uri_to_path(&raw)),
        }
    }
    parsed
}

pub fn parse_process_args() -> CliArgs {
    let args: Vec<String> = env::args().skip(1).collect();
    parse_args(args)
}

pub fn resolve_arg_path(cwd: &str, raw: &str) -> PathBuf {
    let p = PathBuf::from(raw);
    if p.is_absolute() {
        p
    } else if cwd.is_empty() {
        env::current_dir().unwrap_or_default().join(p)
    } else {
        PathBuf::from(cwd).join(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_args_handles_flags_and_positionals() {
        let args = parse_args(vec![
            "--debug".into(),
            "--safe".into(),
            "-n".into(),
            "--read-only".into(),
            "--disable-gpu".into(),
            "--disable-spellcheck".into(),
            "-v".into(),
            "--verbose".into(),
            "-vvv".into(),
            "--user-data-dir=/tmp/mt-data".into(),
            "--unknown-flag".into(),
            "notes.md".into(),
        ]);
        assert!(args.debug);
        assert!(args.safe);
        assert!(args.new_window);
        assert!(args.read_only);
        assert!(args.disable_gpu);
        assert!(args.disable_spellcheck);
        assert_eq!(args.verbose, 5);
        assert_eq!(args.user_data_dir.as_deref(), Some("/tmp/mt-data"));
        assert_eq!(args.positional, vec!["notes.md"]);
    }

    #[test]
    fn parse_args_handles_double_dash_and_user_data_dir_value() {
        let args = parse_args(vec![
            "--user-data-dir".into(),
            "/custom/dir".into(),
            "--".into(),
            "--not-a-flag.md".into(),
            "-another.md".into(),
        ]);
        assert_eq!(args.user_data_dir.as_deref(), Some("/custom/dir"));
        assert_eq!(
            args.positional,
            vec!["--not-a-flag.md".to_string(), "-another.md".to_string()]
        );
    }

    #[test]
    fn file_uri_to_path_converts_valid_file_urls_only() {
        let temp = tempfile::tempdir().unwrap();
        let file_path = temp.path().join("hello world.md");
        let url = Url::from_file_path(&file_path).unwrap().to_string();
        assert_eq!(PathBuf::from(file_uri_to_path(&url)), file_path);
        assert_eq!(file_uri_to_path("relative/doc.md"), "relative/doc.md");
        assert_eq!(file_uri_to_path("file://invalid[::"), "file://invalid[::");
    }

    #[test]
    fn resolve_arg_path_resolves_relative_and_preserves_absolute() {
        let temp = tempfile::tempdir().unwrap();
        let cwd = temp.path().to_string_lossy().into_owned();
        assert_eq!(resolve_arg_path(&cwd, "sub/a.md"), temp.path().join("sub/a.md"));

        let abs = temp.path().join("abs.md");
        let abs_str = abs.to_string_lossy().into_owned();
        assert_eq!(resolve_arg_path(&cwd, &abs_str), abs);
    }
}
