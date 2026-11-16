use std::env;
use std::fs::File;

fn main() -> mp4::Result<()> {
    let args: Vec<String> = env::args().collect();

    if args.len() < 2 {
        println!("Usage: simple <filename>");
        std::process::exit(1);
    }

    let filename = &args[1];
    let f = File::open(filename)?;
    let mp4 = mp4::read_mp4(f)?;

    println!("Major Brand: {}", mp4.major_brand());

    for track in mp4.tracks().values() {
        println!(
            "Track: #{}({}) {} {}",
            track.track_id(),
            track.language(),
            track.track_type()?,
            track.box_type()?,
        );
    }
    Ok(())
}
