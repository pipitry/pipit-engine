use pipit_ui::text::{Font, TtfHost};
use std::{env, fs, path::PathBuf};

pub fn scalable(host: &TtfHost, points: f32) -> Option<pipit_ui::Ttf<'_>> {
    let bytes = fs::read(font_path(false)?).unwrap();
    Some(pipit_ui::Ttf::scalable(host, bytes, points).unwrap())
}

pub fn world_emitter(host: &TtfHost, side: u32) -> Option<pipit_ui::UiEmitter<pipit_ui::Ttf<'_>>> {
    Some(pipit_ui::UiEmitter::new(scalable(host, 26.)?, [side; 2]).unwrap())
}

pub fn system_font(host: &TtfHost, cjk: bool) -> Option<Font<'_>> {
    let path = font_path(cjk)?;
    assert_eq!(host.version(), 3_002_002);
    eprintln!("SDL3_ttf 3.2.2, 20 pt: {}", path.display());
    Some(host.open_font(fs::read(path).unwrap(), 20.0).unwrap())
}

pub fn find_font(variable: &str, paths: &[&str], required: bool) -> Option<PathBuf> {
    let font = paths.iter().map(PathBuf::from).find(|p| p.is_file());
    if font.is_none() {
        assert!(
            !required,
            "no system font: set {variable} to a suitable font file"
        );
        eprintln!("SKIP: no system font, set {variable} to a suitable font file");
    }
    font
}

pub fn font_path(cjk: bool) -> Option<PathBuf> {
    let (variable, paths): (_, &[&str]) = if cjk {
        (
            "PIPIT_TEXT_CJK_FONT",
            &[
                "/System/Library/Fonts/PingFang.ttc",
                "/System/Library/Fonts/Hiragino Sans GB.ttc",
                "/System/Library/Fonts/STHeiti Light.ttc",
                "/System/Library/Fonts/Supplemental/Songti.ttc",
            ],
        )
    } else {
        (
            "PIPIT_TEXT_FONT",
            &[
                "/System/Library/Fonts/Supplemental/Arial.ttf",
                "/System/Library/Fonts/Helvetica.ttc",
            ],
        )
    };
    let path = env::var_os(variable).map(PathBuf::from).or_else(|| {
        find_font(
            variable,
            paths,
            env::var("PIPIT_REQUIRE_SYSTEM_FONT").as_deref() == Ok("1"),
        )
    })?;
    assert!(
        path.is_file(),
        "{variable}: missing font {}",
        path.display()
    );
    Some(path)
}
