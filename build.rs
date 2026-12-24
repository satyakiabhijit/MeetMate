fn main() {
    println!("cargo:rerun-if-changed=installer/meetmate.ico");
    #[cfg(target_os = "windows")]
    {
        if std::path::Path::new("installer/meetmate.ico").is_file() {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("installer/meetmate.ico");
            res.set("ProductName", "MeetMate");
            res.set(
                "FileDescription",
                "MeetMate — Invisible Windows Meeting & Interview Copilot",
            );
            if let Err(err) = res.compile() {
                println!("cargo:warning=Failed embedding Windows exe icon: {err}");
            }
        }
    }
}
