use std::path::PathBuf;

fn main() -> mojave_ui::gtk::glib::ExitCode {
    let dir = std::env::args_os().nth(1).map(|a| std::path::absolute(PathBuf::from(a)).unwrap_or_default());
    mojave_ui::standalone::run(mojave_files::APP, move |ctx| match &dir {
        Some(d) => mojave_files::build_at(ctx, d.clone()),
        None => mojave_files::build(ctx),
    })
}
