use mojave_ui::standalone;

fn main() -> mojave_ui::gtk::glib::ExitCode {
    let page = std::env::args().nth(1);
    if let Some(p) = page.as_deref().filter(|p| !mojave_settings::page_ids().any(|id| id == *p)) {
        let ids: Vec<_> = mojave_settings::page_ids().collect();
        eprintln!("mojave-settings: unknown page `{p}` (pages: {})", ids.join(", "));
        return mojave_ui::gtk::glib::ExitCode::FAILURE;
    }
    standalone::run(mojave_settings::APP, move |ctx| mojave_settings::build_at(ctx, page.as_deref()))
}
