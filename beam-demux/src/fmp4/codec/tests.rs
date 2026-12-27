use super::*;
use crate::fmp4::TrackOutput;
use crate::test_media::{
    H264_AAC, H264_AC3_EAC3_FLAC, HEVC, TrackSpec, VP9_OPUS, block, colour, display_size, matroska,
    remuxer,
};
use proptest::prelude::*;

/// The codec strings of a file's audio and video tracks.
fn codecs(bytes: &[u8]) -> Vec<String> {
    remuxer(bytes)
        .tracks()
        .iter()
        .filter_map(|track| match &track.output {
            TrackOutput::Media(format) => Some(format.codec.clone()),
            TrackOutput::Text(_) | TrackOutput::Unplayable(_) => None,
        })
        .collect()
}

fn entry(bytes: &[u8], kind: &str) -> Vec<u8> {
    remuxer(bytes)
        .tracks()
        .iter()
        .find_map(|track| match &track.output {
            TrackOutput::Media(format) if format.entry[4..8] == *kind.as_bytes() => {
                Some(format.entry.clone())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no {kind} entry"))
}

/// The content of the box `kind` somewhere inside `bytes`.
fn content(bytes: &[u8], kind: &[u8; 4]) -> Vec<u8> {
    let at = bytes
        .windows(4)
        .position(|window| window == kind)
        .expect("the box is there");
    let size = u32::from_be_bytes(bytes[at - 4..at].try_into().expect("four bytes"));
    bytes[at + 4..at - 4 + size as usize].to_vec()
}

#[test]
fn a_file_is_named_by_the_codecs_a_browser_is_asked_about() {
    // The profile and level are the encoder's; the shape is what a browser
    // parses.
    let h264 = codecs(H264_AAC);
    assert!(h264[0].starts_with("avc1.42C0"), "{h264:?}");
    assert_eq!(h264[1], "mp4a.40.2");
    assert_eq!(codecs(VP9_OPUS), ["vp09.00.10.08", "opus"]);
    let hevc = codecs(HEVC);
    assert!(hevc[0].starts_with("hvc1.1.6.L30"), "{hevc:?}");
    assert_eq!(codecs(H264_AC3_EAC3_FLAC)[1..], ["ac-3", "ec-3", "flac"]);
}

/// The strings an Apple HDR10 HEVC file and an AV1 main-profile file go by.
#[test]
fn profiles_tiers_and_bit_depths_reach_the_codec_string() {
    let mut hevc = vec![0; 23];
    hevc[0] = 1;
    hevc[1] = 0x22; // high tier, main 10
    hevc[2] = 0x20; // compatible with main 10
    hevc[6] = 0xB0;
    hevc[12] = 153;
    assert_eq!(
        hevc_codec_string(&hevc).as_deref(),
        Some("hvc1.2.4.H153.B0")
    );

    for (flags, expected) in [
        (0x00, "av01.0.08M.08"),
        (0x40, "av01.0.08M.10"),
        (0xE0, "av01.0.08H.12"),
    ] {
        assert_eq!(
            av1_codec_string(&[0x81, 0x08, flags, 0]).as_deref(),
            Some(expected)
        );
    }

    // Object type 5 (HE-AAC), and 42 (xHE-AAC) in its escaped form.
    assert_eq!(aac_object_type(&[0x2B, 0x92]), Some(5));
    assert_eq!(aac_object_type(&[0xF9, 0x46]), Some(42));
}

/// The boxes FFmpeg's own MP4 muxer writes for these streams.
#[test]
fn dolby_configuration_is_read_out_of_the_first_frame() {
    // 48 kHz, bsid 8, stereo, no LFE, 64 kbit/s.
    let ac3 = content(&entry(H264_AC3_EAC3_FLAC, "ac-3"), b"dac3");
    assert_eq!(ac3, [0x10, 0x10, 0x80]);
    // 32 kbit/s, 48 kHz, bsid 16, mono, no LFE, no dependent substream.
    let eac3 = content(&entry(H264_AC3_EAC3_FLAC, "ec-3"), b"dec3");
    assert_eq!(eac3, [0x01, 0x00, 0x20, 0x02, 0x00]);
}

/// 7.1 E-AC-3 is a 5.1 substream followed by a dependent one.
#[test]
fn a_dependent_dolby_substream_is_declared() {
    // Sync, type and size (32 bytes), 48 kHz of six blocks, 3/2 with LFE,
    // bsid 16.
    fn substream(stream_type: u32) -> Vec<u8> {
        let mut out = pack_bits(&[
            (AC3_SYNC_WORD, 16),
            (stream_type, 2),
            (0, 3),
            (15, 11),
            (0, 2),
            (3, 2),
            (7, 3),
            (1, 1),
            (16, 5),
        ]);
        out.resize(32, 0);
        out
    }
    let frame = [substream(0), substream(1)].concat();
    let config = eac3_specific_box(&frame).expect("a configuration");
    let mut bits = BitReader::new(&config[8..]);
    let fields = [13, 3, 2, 5, 1, 1, 3, 3, 1, 3, 4, 9].map(|width| bits.read(width));
    assert_eq!(
        fields.map(Option::unwrap),
        [16, 0, 0, 16, 0, 0, 0, 7, 1, 0, 1, 2]
    );
}

#[test]
fn opus_and_flac_configuration_is_rewritten_for_mp4() {
    let mut head = b"OpusHead".to_vec();
    head.extend([1, 2, 0x38, 0x01, 0x80, 0xBB, 0, 0, 0x01, 0x02, 0]);
    let opus = opus_specific_box(&head).expect("a configuration");
    assert_eq!(
        content(&opus, b"dOps"),
        [0, 2, 0x01, 0x38, 0, 0, 0xBB, 0x80, 0x02, 0x01, 0]
    );
    // Surround: the stream counts and channel map follow, and must be whole.
    head[18] = 1;
    head[9] = 6;
    assert!(opus_specific_box(&head).is_none());
    head.extend([4, 2, 0, 4, 1, 2, 3, 5]);
    let surround = opus_specific_box(&head).expect("a configuration");
    assert!(surround.ends_with(&[1, 4, 2, 0, 4, 1, 2, 3, 5]));

    let flac = content(&entry(H264_AC3_EAC3_FLAC, "fLaC"), b"dfLa");
    // The one block kept says it is the last, whatever followed it.
    assert_eq!(flac[..8], [0, 0, 0, 0, 0x80, 0, 0, 34]);
    assert_eq!(flac.len(), 4 + 4 + 34);
}

/// Without these a DVD rip plays squeezed, and VP9 HDR plays grey.
#[test]
fn pixel_shape_and_colour_are_carried_over() {
    let mut video = TrackSpec::h264(1);
    // 64x64 stored, shown 16:9, in BT.2020 PQ.
    video.video_extra = [display_size(1024, 576), colour(9, 16, 9)].concat();
    let file = matroska(None, &[video], &[block(1, 0, true, b"x")]);
    let entry = entry(&file, "avc1");
    assert_eq!(content(&entry, b"pasp"), [0, 0, 0, 16, 0, 0, 0, 9]);
    assert_eq!(
        content(&entry, b"colr"),
        *b"nclx\x00\x09\x00\x10\x00\x09\x80"
    );

    let square = matroska(None, &[TrackSpec::h264(1)], &[block(1, 0, true, b"x")]);
    let entry = super::tests::entry(&square, "avc1");
    for absent in [b"pasp", b"colr"] {
        assert!(!entry.windows(4).any(|window| window == absent));
    }
}

#[test]
fn vp9_colour_details_come_from_its_keyframe() {
    fn keyframe(profile: (u32, u32), rest: &[(u32, usize)]) -> Vec<u8> {
        let mut fields = vec![(2, 2), (profile.0, 1), (profile.1, 1)];
        if profile == (1, 1) {
            fields.push((0, 1));
        }
        fields.extend([(0, 1), (0, 1), (1, 1), (0, 1), (0x49_8342, 24)]);
        fields.extend(rest);
        pack_bits(&fields)
    }
    let read = |frame: Vec<u8>| {
        Vp9Config::from_keyframe(&frame).map(|vp9| {
            (
                vp9.profile,
                vp9.bit_depth,
                vp9.chroma_subsampling,
                vp9.is_full_range,
            )
        })
    };

    // Profile 2, ten bits, BT.2020, studio range.
    assert_eq!(
        read(keyframe((0, 1), &[(0, 1), (5, 3), (0, 1)])),
        Some((2, 10, 1, false))
    );
    // Profile 3, twelve bits, full range, 4:2:2.
    let wide = [(1, 1), (2, 3), (1, 1), (1, 1), (0, 1), (0, 1)];
    assert_eq!(read(keyframe((1, 1), &wide)), Some((3, 12, 2, true)));
    // Profile 1, RGB, which has no range or subsampling to state.
    assert_eq!(
        read(keyframe((1, 0), &[(7, 3), (0, 1)])),
        Some((1, 8, 3, true))
    );

    // An inter frame, and a frame of something else.
    let mut inter = keyframe((0, 0), &[(2, 3), (0, 1)]);
    inter[0] |= 0b100;
    assert_eq!(read(inter), None);
    assert_eq!(read(b"not vp9 at all".to_vec()), None);
}

#[test]
fn a_track_without_its_configuration_is_refused_with_a_reason() {
    let mut bare = TrackSpec::h264(1);
    bare.private.clear();
    let mut dts = TrackSpec::aac(2);
    dts.codec_id = "A_DTS";
    let file = matroska(None, &[bare, dts], &[block(1, 0, true, b"x")]);

    let remuxer = remuxer(&file);
    let reasons: Vec<&str> = remuxer
        .tracks()
        .iter()
        .map(|track| match &track.output {
            TrackOutput::Unplayable(reason) => reason.as_str(),
            other => panic!("expected a refusal, got {other:?}"),
        })
        .collect();
    assert!(reasons[0].contains("configuration"), "{reasons:?}");
    assert!(reasons[1].contains("A_DTS"), "{reasons:?}");
    assert_eq!(remuxer.init_segment(1), None);
}

proptest! {
    /// Private bytes and frames are the file's, and so are anything at all.
    #[test]
    fn no_codec_header_panics(bytes in proptest::collection::vec(any::<u8>(), 0..64)) {
        let _ = avc_codec_string(&bytes);
        let _ = hevc_codec_string(&bytes);
        let _ = av1_codec_string(&bytes);
        let _ = aac_object_type(&bytes);
        let _ = Vp9Config::from_keyframe(&bytes);
        let _ = opus_specific_box(&[b"OpusHead", bytes.as_slice()].concat());
        let _ = flac_specific_box(&[b"fLaC", bytes.as_slice()].concat());
        let synced = [&[0x0B, 0x77], bytes.as_slice()].concat();
        let _ = ac3_specific_box(&synced);
        let _ = eac3_specific_box(&synced);
    }
}
