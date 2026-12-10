use mojave_core::phase::Phase;
use mojave_theme::wallpaper::{Environment, SceneId, write_png};
use std::path::Path;

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let id = SceneId::ALL.into_iter().find(|s| args.get(1).is_some_and(|a| a == s.id())).expect("scene id");
    let phase = Phase::ALL.into_iter().find(|p| args.get(2).is_some_and(|a| a == p.id())).expect("phase id");
    let t = args.get(3).and_then(|a| a.parse().ok()).unwrap_or(6.0);
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/headless/preview-{}-{}.png",
        id.id(),
        phase.id()
    ));
    write_png(id, &Environment::fixed(phase), t, 1920, 1080, &path)?;
    println!("{}", path.display());
    Ok(())
}
