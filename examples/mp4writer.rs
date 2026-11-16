use mp4::{Mp4Config, Mp4Writer};
use std::io::Cursor;

fn main() -> mp4::Result<()> {
    let config = Mp4Config {
        major_brand: (*b"isom").into(),
        minor_version: 512,
        compatible_brands: vec![
            (*b"isom").into(),
            (*b"iso2").into(),
            (*b"avc1").into(),
            (*b"mp41").into(),
        ],
        timescale: 1000,
    };

    let data = Cursor::new(Vec::<u8>::new());
    let mut writer = Mp4Writer::write_start(data, &config)?;
    writer.write_end()?;

    let data: Vec<u8> = writer.into_writer().into_inner();
    println!("{data:?}");
    Ok(())
}
