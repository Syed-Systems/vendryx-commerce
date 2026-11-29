use std::{env, fs, path::PathBuf, process::ExitCode};

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let Some(directory) = args.next().map(PathBuf::from) else {
        eprintln!("usage: validate-theme <theme-directory>");
        return ExitCode::FAILURE;
    };
    if args.next().is_some() {
        eprintln!("usage: validate-theme <theme-directory>");
        return ExitCode::FAILURE;
    }
    let theme = directory
        .file_name()
        .unwrap_or(directory.as_os_str())
        .to_string_lossy();
    let contents = match fs::read_to_string(directory.join("theme.json")) {
        Ok(contents) => contents,
        Err(error) => {
            eprintln!("FAIL: {theme}: theme.json:1: {error}");
            return ExitCode::FAILURE;
        }
    };
    match stheno_storefront::schema::parse_manifest(&contents) {
        Ok(_) => ExitCode::SUCCESS,
        Err(errors) => {
            for error in errors {
                eprintln!(
                    "FAIL: {theme}: theme.json:1: {}: {}",
                    error.path, error.message
                );
            }
            ExitCode::FAILURE
        }
    }
}
