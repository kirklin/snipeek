//! Draws the app icon from the formula of the mark: `cargo run --example icon -- folder`.

use snipeek::logo::{TILE, icon};

fn main() -> anyhow::Result<()> {
    let folder = std::path::PathBuf::from(std::env::args().nth(1).expect("a folder"));
    std::fs::create_dir_all(&folder)?;
    for points in [16u32, 32, 128, 256, 512] {
        for scale in [1u32, 2] {
            let name = match scale {
                1 => format!("icon_{points}x{points}.png"),
                _ => format!("icon_{points}x{points}@2x.png"),
            };
            std::fs::write(folder.join(name), icon(points * scale, TILE)?.to_png()?)?;
        }
    }
    Ok(())
}
