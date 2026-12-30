use pipit_engine::sdl::{Error, window::Window};

fn main() -> Result<(), Error> {
    let window = Window::new("Pipit", [320, 180], true)?;
    println!("{:?}", window.metrics()?);
    Ok(())
}
