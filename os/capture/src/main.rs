//! QEMU has no screendump surface for a VirGL scanout. Read one full raw
//! frame from the disposable VM's private Unix display socket instead.
#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::{env, fs::File, io::{self, Read, Write}, os::unix::net::UnixStream, time::Duration};

    let mut args = env::args_os().skip(1);
    let mut display = UnixStream::connect(args.next().ok_or("Missing QEMU display socket")?)?;
    display.set_read_timeout(Some(Duration::from_secs(6)))?;
    display.set_write_timeout(Some(Duration::from_secs(6)))?;
    let path = args.next().ok_or("Missing output filename")?;

    // QEMU's RFB 3.8 test display offers exactly one mode, None.
    fn expect(stream: &mut UnixStream, expected: &[u8]) -> io::Result<()> {
        let mut bytes = vec![0; expected.len()];
        stream.read_exact(&mut bytes)?;
        if bytes != expected {
            return Err(io::Error::other("Unexpected QEMU display response"));
        }
        Ok(())
    }
    const VERSION: &[u8] = b"RFB 003.008\n";
    expect(&mut display, VERSION)?;
    display.write_all(VERSION)?;
    expect(&mut display, &[1, 1])?;
    display.write_all(&[1])?;
    expect(&mut display, &[0; 4])?;
    display.write_all(&[1])?; // shared display
    let mut size = [0; 4];
    display.read_exact(&mut size)?;
    let [a, b, c, d] = size;
    let width = u16::from_be_bytes([a, b]) as u32;
    let height = u16::from_be_bytes([c, d]) as u32;
    if !(1..=8192).contains(&width) || !(1..=4320).contains(&height) { return Err("Invalid VM extent".into()) }
    // Little-endian, 32 bpp, depth 24, 8 bits per channel, RGB shifts 16/8/0.
    expect(&mut display, &[32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0])?;
    let mut len = [0; 4];
    display.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    if len > 1024 { return Err("Invalid QEMU name".into()) }
    display.read_exact(&mut vec![0; len])?;
    // Request the whole screen. QEMU returns one rectangle with raw pixels.
    display.write_all(&[3, 0, 0, 0, 0, 0, a, b, c, d])?;
    expect(&mut display, &[0, 0, 0, 1, 0, 0, 0, 0, a, b, c, d, 0, 0, 0, 0])?;
    let mut pixels = vec![0; (width * height * 4) as usize];
    display.read_exact(&mut pixels)?;
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    let mut encoder = png::Encoder::new(File::create_new(path)?, width, height);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&pixels)?;
    writer.finish()?;
    Ok(())
}

#[cfg(not(unix))]
fn main() {
    eprintln!("This test runs on a Linux QEMU host.");
}
