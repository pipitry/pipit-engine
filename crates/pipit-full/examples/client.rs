fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("Pipit Core: {} Hz", pipit_full::core::clock::HZ);
    #[cfg(feature = "sdl")]
    let _window = pipit_full::window::Window::new("Pipit Core", [320, 180], true)?;
    Ok(())
}
