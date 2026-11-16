use mp4::{
    AudioObjectType, AvcProfile, ChannelConfig, MediaType, Metadata, Mp4Reader, SampleFreqIndex,
    TrackType,
};
use std::fs::{self, File};
use std::io::BufReader;
use std::time::Duration;

#[test]
fn test_read_mp4() {
    let mut mp4 = get_reader("tests/samples/minimal.mp4");

    assert_eq!(2591, mp4.size());

    // ftyp.
    assert_eq!(4, mp4.compatible_brands().len());

    // Check compatible_brands.
    let brands = vec![
        String::from("isom"),
        String::from("iso2"),
        String::from("avc1"),
        String::from("mp41"),
    ];

    for b in brands {
        let t = mp4.compatible_brands().iter().any(|x| x.to_string() == b);
        assert!(t);
    }

    assert_eq!(mp4.duration(), Duration::from_millis(62));
    assert_eq!(mp4.timescale(), 1000);
    assert_eq!(mp4.tracks().len(), 2);

    let sample_count = mp4.sample_count(1).unwrap();
    assert_eq!(sample_count, 1);
    let sample_1_1 = mp4.read_sample(1, 1).unwrap().unwrap();
    assert_eq!(sample_1_1.bytes.len(), 751);
    assert_eq!(
        sample_1_1,
        mp4::Mp4Sample {
            start_time: 0,
            duration: 512,
            rendering_offset: 0,
            is_sync: true,
            bytes: mp4::Bytes::from(vec![0x0u8; 751]),
        }
    );
    let eos = mp4.read_sample(1, 2).unwrap();
    assert!(eos.is_none());

    let sample_count = mp4.sample_count(2).unwrap();
    assert_eq!(sample_count, 3);
    let sample_2_1 = mp4.read_sample(2, 1).unwrap().unwrap();
    assert_eq!(sample_2_1.bytes.len(), 179);
    assert_eq!(
        sample_2_1,
        mp4::Mp4Sample {
            start_time: 0,
            duration: 1024,
            rendering_offset: 0,
            is_sync: true,
            bytes: mp4::Bytes::from(vec![0x0u8; 179]),
        }
    );

    let sample_2_2 = mp4.read_sample(2, 2).unwrap().unwrap();
    assert_eq!(
        sample_2_2,
        mp4::Mp4Sample {
            start_time: 1024,
            duration: 1024,
            rendering_offset: 0,
            is_sync: true,
            bytes: mp4::Bytes::from(vec![0x0u8; 180]),
        }
    );

    let sample_2_3 = mp4.read_sample(2, 3).unwrap().unwrap();
    assert_eq!(
        sample_2_3,
        mp4::Mp4Sample {
            start_time: 2048,
            duration: 896,
            rendering_offset: 0,
            is_sync: true,
            bytes: mp4::Bytes::from(vec![0x0u8; 160]),
        }
    );

    let eos = mp4.read_sample(2, 4).unwrap();
    assert!(eos.is_none());

    // track #1
    let track1 = mp4.tracks().get(&1).unwrap();
    assert_eq!(track1.track_id(), 1);
    assert_eq!(track1.track_type().unwrap(), TrackType::Video);
    assert_eq!(track1.media_type().unwrap(), MediaType::H264);
    assert_eq!(track1.video_profile().unwrap(), AvcProfile::AvcHigh);
    assert_eq!(track1.width(), 320);
    assert_eq!(track1.height(), 240);
    assert_eq!(track1.bitrate(), 150_200);
    assert_eq!(track1.frame_rate(), 25.00);

    // track #2
    let track2 = mp4.tracks().get(&2).unwrap();
    assert_eq!(track2.track_type().unwrap(), TrackType::Audio);
    assert_eq!(track2.media_type().unwrap(), MediaType::AAC);
    assert_eq!(
        track2.audio_profile().unwrap(),
        AudioObjectType::AacLowComplexity
    );
    assert_eq!(
        track2.sample_freq_index().unwrap(),
        SampleFreqIndex::Freq48000
    );
    assert_eq!(track2.channel_config().unwrap(), ChannelConfig::Mono);
    assert_eq!(track2.bitrate(), 67695);
}

#[test]
fn test_read_extended_audio_object_type() {
    // Extended audio object type and sample rate index of 15
    let mp4 = get_reader("tests/samples/extended_audio_object_type.mp4");

    let track = mp4.tracks().get(&1).unwrap();
    assert_eq!(track.track_type().unwrap(), TrackType::Audio);
    assert_eq!(track.media_type().unwrap(), MediaType::AAC);
    assert_eq!(
        track.audio_profile().unwrap(),
        AudioObjectType::AudioLosslessCoding
    );
    assert_eq!(
        track
            .trak
            .mdia
            .minf
            .stbl
            .stsd
            .mp4a
            .as_ref()
            .unwrap()
            .esds
            .as_ref()
            .unwrap()
            .es_desc
            .dec_config
            .dec_specific
            .freq_index,
        15
    );
    assert_eq!(track.channel_config().unwrap(), ChannelConfig::Stereo);
    assert_eq!(track.bitrate(), 839_250);
}

fn get_reader(path: &str) -> Mp4Reader<BufReader<File>> {
    let f = File::open(path).unwrap();
    let f_size = f.metadata().unwrap().len();
    let reader = BufReader::new(f);

    Mp4Reader::read_header(reader, f_size).unwrap()
}

#[test]
fn test_read_metadata() {
    let want_poster = fs::read("tests/samples/big_buck_bunny.jpg").unwrap();
    let want_summary = "Lorem ipsum dolor sit amet, consectetur adipiscing elit. Sed non risus. Suspendisse lectus tortor, dignissim sit amet, adipiscing nec, ultricies sed, dolor. Cras elementum ultrices diam. Maecenas ligula massa, varius a, semper congue, euismod non, mi. Proin porttitor, orci nec nonummy molestie, enim est eleifend mi, non fermentum diam nisl sit amet erat. Duis semper. Duis arcu massa, scelerisque vitae, consequat in, pretium a, enim. Pellentesque congue. Ut in risus volutpat libero pharetra tempor. Cras vestibulum bibendum augue.";
    let mp4 = get_reader("tests/samples/big_buck_bunny_metadata.m4v");
    let metadata = mp4.metadata();
    assert_eq!(metadata.title(), Some("Big Buck Bunny".into()));
    assert_eq!(metadata.year(), Some(2008));
    assert_eq!(metadata.summary(), Some(want_summary.into()));

    assert!(metadata.poster().is_some());
    let poster = metadata.poster().unwrap();
    assert_eq!(poster.len(), want_poster.len());
    assert_eq!(poster, want_poster.as_slice());
}

#[test]
fn test_read_fragments() {
    let mp4 = get_reader("tests/samples/minimal_init.mp4");

    assert_eq!(692, mp4.size());
    assert_eq!(5, mp4.compatible_brands().len());

    let sample_count = mp4.sample_count(1).unwrap();
    assert_eq!(sample_count, 0);

    let f = File::open("tests/samples/minimal_fragment.m4s").unwrap();
    let f_size = f.metadata().unwrap().len();
    let frag_reader = BufReader::new(f);

    let mut mp4_fragment = mp4.read_fragment_header(frag_reader, f_size).unwrap();
    let sample_count = mp4_fragment.sample_count(1).unwrap();
    assert_eq!(sample_count, 1);
    let sample_1_1 = mp4_fragment.read_sample(1, 1).unwrap().unwrap();
    assert_eq!(sample_1_1.bytes.len(), 751);
    assert_eq!(
        sample_1_1,
        mp4::Mp4Sample {
            start_time: 0,
            duration: 512,
            rendering_offset: 0,
            is_sync: true,
            bytes: mp4::Bytes::from(vec![0x0u8; 751]),
        }
    );
    let eos = mp4_fragment.read_sample(1, 2);
    assert!(eos.is_err());
}

/// Read `tests/samples/minimal.mp4` with the 4 bytes at `pos` replaced by
/// `value`, big-endian.
fn read_minimal_with_u32_at(pos: usize, value: u32) -> mp4::Result<()> {
    let mut data = fs::read("tests/samples/minimal.mp4").unwrap();
    data[pos..pos + 4].copy_from_slice(&value.to_be_bytes());
    let size = u64::try_from(data.len()).unwrap();
    Mp4Reader::read_header(std::io::Cursor::new(data), size).map(|_| ())
}

#[test]
fn test_read_child_box_too_small() {
    // The size of the mvhd box, the first child of moov (at 32). Sizes
    // smaller than a box header used to make the reader seek backwards and
    // loop forever.
    const MVHD: usize = 40;
    assert!(read_minimal_with_u32_at(MVHD, 0x6c).is_ok());
    for size in [0, 4, 7] {
        let err = read_minimal_with_u32_at(MVHD, size).unwrap_err();
        assert!(matches!(err, mp4::Error::InvalidData(_)), "{size}: {err}");
    }
}

#[test]
fn test_read_child_box_beyond_parent() {
    // An mvhd box larger than the moov box containing it, but not than the
    // file.
    let err = read_minimal_with_u32_at(40, 0x4f9).unwrap_err();
    assert!(matches!(err, mp4::Error::InvalidData(_)), "{err}");
}

/// Open `data` and read everything from it, as a user of the crate might.
/// Errors are fine; this must not panic, loop or allocate without bound.
fn read_everything(data: Vec<u8>) {
    let size = u64::try_from(data.len()).unwrap();
    let Ok(mut mp4) = Mp4Reader::read_header(std::io::Cursor::new(data), size) else {
        return;
    };
    let _ = mp4.duration();
    let mut track_ids = Vec::new();
    for (id, track) in mp4.tracks() {
        let _ = (track.duration(), track.frame_rate(), track.bitrate());
        track_ids.push(*id);
    }
    for id in track_ids {
        let n = mp4.sample_count(id).unwrap_or(0).min(100);
        for sample_id in 0..=n + 1 {
            let _ = mp4.read_sample(id, sample_id);
            let _ = mp4.sample_offset(id, sample_id);
            let _ = mp4.sample_time_duration(id, sample_id);
        }
    }
}

#[test]
fn test_read_damaged_sample_tables() {
    // Each of these changes to tests/samples/minimal.mp4 made reading it
    // panic, or (the last) allocate 2 GiB for one sample.
    let words = [
        (60, 0),            // mvhd timescale: divide by zero
        (311, 0),           // mdhd timescale: divide by zero
        (632, 0),           // stco entry count: chunk id 0
        (636, 0),           // stsc samples_per_chunk: divide by zero
        (604, 0),           // stts sample count: sample beyond stts
        (1091, 1),          // stts of the second track
        (656, 0x8000_0000), // stsz sample size
    ];
    for (pos, value) in words {
        let mut data = fs::read("tests/samples/minimal.mp4").unwrap();
        data[pos..pos + 4].copy_from_slice(&u32::to_be_bytes(value));
        read_everything(data);
    }
    // mvhd version 1: the duration becomes huge.
    let mut data = fs::read("tests/samples/minimal.mp4").unwrap();
    data[48] = 1;
    read_everything(data);
}

/// Variants of `data`: every truncation, and each byte and each 4-byte
/// word replaced by a few values that make sizes, counts and offsets zero,
/// small or huge.
fn damaged_variants(data: &[u8]) -> impl Iterator<Item = Vec<u8>> + '_ {
    let truncated = (0..data.len()).map(|len| data[..len].to_vec());
    let bytes = (0..data.len()).flat_map(move |pos| {
        [0x00, 0x01, 0x7F, 0x80, 0xFF]
            .into_iter()
            .map(move |value| {
                let mut damaged = data.to_vec();
                damaged[pos] = value;
                damaged
            })
    });
    let words = (0..data.len().saturating_sub(3)).flat_map(move |pos| {
        [0, 1, 0x8000_0000, u32::MAX].into_iter().map(move |value| {
            let mut damaged = data.to_vec();
            damaged[pos..pos + 4].copy_from_slice(&value.to_be_bytes());
            damaged
        })
    });
    truncated.chain(bytes).chain(words)
}

#[test]
fn test_read_damaged_files() {
    for path in [
        "tests/samples/minimal.mp4",
        "tests/samples/minimal_init.mp4",
        "tests/samples/extended_audio_object_type.mp4",
    ] {
        let data = fs::read(path).unwrap();
        for damaged in damaged_variants(&data) {
            read_everything(damaged);
        }
    }
}

#[test]
fn test_read_damaged_fragments() {
    let init = fs::read("tests/samples/minimal_init.mp4").unwrap();
    let init = Mp4Reader::read_header(
        std::io::Cursor::new(&init[..]),
        u64::try_from(init.len()).unwrap(),
    )
    .unwrap();
    let fragment = fs::read("tests/samples/minimal_fragment.m4s").unwrap();
    for damaged in damaged_variants(&fragment) {
        let size = u64::try_from(damaged.len()).unwrap();
        let Ok(mut mp4) = init.read_fragment_header(std::io::Cursor::new(damaged), size) else {
            continue;
        };
        let track_ids: Vec<u32> = mp4.tracks().keys().copied().collect();
        for id in track_ids {
            let n = mp4.sample_count(id).unwrap_or(0).min(100);
            for sample_id in 0..=n + 1 {
                let _ = mp4.read_sample(id, sample_id);
                let _ = mp4.sample_offset(id, sample_id);
                let _ = mp4.sample_time_duration(id, sample_id);
            }
        }
    }
}

#[test]
fn test_write_track_timescale_zero() {
    // A timescale of 0 made writing samples divide by zero.
    let config = mp4::Mp4Config {
        major_brand: (*b"isom").into(),
        minor_version: 0,
        compatible_brands: vec![],
        timescale: 1000,
    };
    let mut writer =
        mp4::Mp4Writer::write_start(std::io::Cursor::new(Vec::new()), &config).unwrap();
    let track = mp4::TrackConfig {
        track_type: TrackType::Video,
        timescale: 0,
        language: String::from("und"),
        media_conf: mp4::MediaConfig::AvcConfig(mp4::AvcConfig {
            width: 16,
            height: 16,
            seq_param_set: vec![0x67, 66, 0, 30, 0x80],
            pic_param_set: vec![0x68, 0xCE, 0x38, 0x80],
        }),
    };
    assert!(writer.add_track(&track).is_err());
}
