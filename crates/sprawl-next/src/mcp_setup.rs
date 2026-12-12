//! The setup command shown in Settings and Advisor.

fn command(exe: &str) -> String {
    format!("claude mcp add --scope user sprawl -- \"{exe}\" --mcp")
}

pub(crate) fn setup_command() -> String {
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "sprawl.exe".into());
    command(&exe)
}

pub(crate) fn copy(clipboard: impl FnOnce(&str) -> bool) -> Result<(), &'static str> {
    clipboard(&setup_command()).then_some(()).ok_or("Couldn't put the setup command on the clipboard.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_setup_command_is_user_scoped_and_quotes_the_executable() {
        assert_eq!(command(r"C:\Program Files\Sprawl\sprawl.exe"),
            r#"claude mcp add --scope user sprawl -- "C:\Program Files\Sprawl\sprawl.exe" --mcp"#);
    }
}
