//! Reading a disc structure for its main title (issue #234), over real
//! folders of minimal IFOs, playlists and stream files.

use super::fixtures::{TitleSet, mpls, ticks, write_blu_ray, write_dvd, write_sized};
use super::*;
use proptest::prelude::*;
use tempfile::TempDir;

const MINUTE: Duration = Duration::from_secs(60);

fn read(root: &Path, disc: &Path, kind: DiscKind) -> DiscRead {
    read_disc(root, disc, kind, &PathPolicy::default())
}

fn names(paths: &[PathBuf]) -> Vec<String> {
    paths
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn a_dvd_plays_the_title_set_its_ifo_says_lasts_longest() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    // The film is set 2; set 1, an extra, is larger (a higher bit rate)
    // but shorter, so bytes alone would pick the wrong one.
    let disc = write_dvd(
        &root.join("Heat (1995)"),
        &[
            TitleSet {
                set: 1,
                parts: &[4000, 4000],
                duration: Some(10 * MINUTE),
            },
            TitleSet {
                set: 2,
                parts: &[1000, 1000, 500],
                duration: Some(170 * MINUTE),
            },
        ],
    );

    let found = read(root, &disc, DiscKind::Dvd);

    assert_eq!(
        names(&found.title),
        ["VTS_02_1.VOB", "VTS_02_2.VOB", "VTS_02_3.VOB"]
    );
    assert_eq!(
        found.streams, 5,
        "every title file is a stream, played or not"
    );
    assert!(!found.failed);
}

#[test]
fn a_dvd_whose_ifos_cannot_all_be_read_plays_its_largest_title_set() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let disc = write_dvd(
        &root.join("Heat (1995)"),
        &[
            TitleSet {
                set: 1,
                parts: &[4000, 4000],
                duration: Some(10 * MINUTE),
            },
            TitleSet {
                set: 2,
                parts: &[1000, 1000],
                duration: None,
            },
        ],
    );
    // A second title set with an IFO that is no IFO.
    write_sized(&disc.join("VTS_03_1.VOB"), 100);
    std::fs::write(disc.join("VTS_03_0.IFO"), b"not an ifo").unwrap();

    let found = read(root, &disc, DiscKind::Dvd);

    assert_eq!(names(&found.title), ["VTS_01_1.VOB", "VTS_01_2.VOB"]);
}

#[test]
fn a_dvd_plays_a_title_set_only_up_to_its_first_missing_part() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let disc = write_dvd(
        &root.join("Heat (1995)"),
        &[TitleSet {
            set: 1,
            parts: &[1000, 1000, 1000],
            duration: Some(100 * MINUTE),
        }],
    );
    std::fs::remove_file(disc.join("VTS_01_2.VOB")).unwrap();

    let found = read(root, &disc, DiscKind::Dvd);

    assert_eq!(names(&found.title), ["VTS_01_1.VOB"]);
}

#[test]
fn a_blu_ray_plays_its_longest_playlist_in_order_each_clip_once() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let disc = write_blu_ray(
        &root.join("Heat (1995)"),
        &[("00001", 3000), ("00002", 2000), ("00003", 9000)],
        &[
            // A trailer on the largest clip.
            ("00000.mpls", mpls(&[("00003", 0, ticks(120))])),
            // The film: clip 2, then clip 1, then clip 2 again.
            (
                "00800.mpls",
                mpls(&[
                    ("00002", 0, ticks(3000)),
                    ("00001", ticks(10), ticks(3010)),
                    ("00002", ticks(3000), ticks(4000)),
                ]),
            ),
        ],
    );

    let found = read(root, &disc, DiscKind::BluRay);

    assert_eq!(names(&found.title), ["00002.m2ts", "00001.m2ts"]);
    assert_eq!(found.streams, 3);
}

#[test]
fn a_blu_ray_passes_over_a_playlist_whose_clips_are_not_all_there() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let disc = write_blu_ray(
        &root.join("Heat (1995)"),
        &[("00001", 3000), ("00002", 2000)],
        &[
            ("00001.mpls", mpls(&[("00001", 0, ticks(600))])),
            (
                "00002.mpls",
                mpls(&[("00002", 0, ticks(6000)), ("00009", 0, ticks(60))]),
            ),
        ],
    );

    let found = read(root, &disc, DiscKind::BluRay);

    assert_eq!(names(&found.title), ["00001.m2ts"]);
}

#[test]
fn a_blu_ray_with_no_readable_playlist_plays_its_largest_clip() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let disc = write_blu_ray(
        &root.join("Heat (1995)"),
        &[("00001", 3000), ("00002", 9000), ("00003", 2000)],
        &[("00001.mpls", b"MPLS but truncated".to_vec())],
    );

    let found = read(root, &disc, DiscKind::BluRay);

    assert_eq!(names(&found.title), ["00002.m2ts"]);
}

#[test]
fn an_empty_disc_plays_nothing() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let disc = write_dvd(&root.join("Heat (1995)"), &[]);

    let found = read(root, &disc, DiscKind::Dvd);

    assert_eq!(found, DiscRead::default());
}

/// A stream file an administrator ignored is not played, though it is the
/// largest; it still shows the disc is there.
#[test]
fn an_ignored_stream_file_is_not_played() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let disc = write_blu_ray(
        &root.join("Heat (1995)"),
        &[("00001", 3000), ("00002", 9000)],
        &[],
    );
    let policy = PathPolicy::new(["**/00002.m2ts"]).unwrap();

    let found = read_disc(root, &disc, DiscKind::BluRay, &policy);

    assert_eq!(names(&found.title), ["00001.m2ts"]);
    assert_eq!(found.streams, 2);
}

/// Nothing is read through a link: a stream file or a playlist that is one
/// is no file of the disc, and a disc root that is one is no disc.
#[cfg(unix)]
#[test]
fn a_disc_follows_no_link() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("library");
    let outside = dir.path().join("outside");
    let elsewhere = write_blu_ray(
        &outside,
        &[("00001", 9000)],
        &[("00001.mpls", mpls(&[("00001", 0, ticks(9000))]))],
    );
    let disc = write_blu_ray(
        &root.join("Heat (1995)"),
        &[("00002", 1000), ("00003", 2000)],
        &[("00002.mpls", mpls(&[("00002", 0, ticks(600))]))],
    );
    std::os::unix::fs::symlink(
        elsewhere.join("STREAM/00001.m2ts"),
        disc.join("STREAM/00001.m2ts"),
    )
    .unwrap();
    std::os::unix::fs::symlink(
        elsewhere.join("PLAYLIST/00001.mpls"),
        disc.join("PLAYLIST/00001.mpls"),
    )
    .unwrap();

    let found = read(&root, &disc, DiscKind::BluRay);
    assert_eq!(names(&found.title), ["00002.m2ts"]);
    assert_eq!(found.streams, 2);

    let linked = root.join("Ronin (1998)");
    std::fs::create_dir_all(&linked).unwrap();
    std::os::unix::fs::symlink(&elsewhere, linked.join("BDMV")).unwrap();
    assert_eq!(
        read(&root, &linked.join("BDMV"), DiscKind::BluRay),
        DiscRead::default()
    );
}

#[test]
fn a_file_is_a_part_only_of_a_title_of_several_files() {
    let title = [
        PathBuf::from("/d/VTS_01_1.VOB"),
        PathBuf::from("/d/VTS_01_2.VOB"),
    ];
    let cases: [(&[PathBuf], &str, Option<u32>); 4] = [
        (&title, "/d/VTS_01_1.VOB", Some(1)),
        (&title, "/d/VTS_01_2.VOB", Some(2)),
        (&title, "/d/VTS_02_1.VOB", None),
        (&title[..1], "/d/VTS_01_1.VOB", None),
    ];
    for (title, path, expected) in cases {
        assert_eq!(part_in(title, Path::new(path)), expected, "{path}");
    }
}

/// The worst a disc can ask of either parser, at the largest file it is
/// read from: every count at its largest, every pointer inside the file.
/// The loops are bounded by those 16-bit counts, so this finishing is the
/// no-hang invariant at its limit.
#[test]
fn the_largest_counts_in_the_largest_files_are_read_to_an_end() {
    let len = usize::try_from(MAX_IFO_BYTES).unwrap();
    let mut ifo = vec![0u8; len];
    ifo[..12].copy_from_slice(b"DVDVIDEO-VTS");
    ifo[0xCC..0xD0].copy_from_slice(&1u32.to_be_bytes());
    ifo[DVD_SECTOR_BYTES..DVD_SECTOR_BYTES + 2].copy_from_slice(&u16::MAX.to_be_bytes());
    // Every chain's offset is 0x10000 past the table, where a 99:59:59 sits.
    for chain in 0..usize::from(u16::MAX) {
        let entry = DVD_SECTOR_BYTES + 8 + 8 * chain + 4;
        ifo[entry..entry + 4].copy_from_slice(&0x10_0000u32.to_be_bytes());
    }
    let time = DVD_SECTOR_BYTES + 0x10_0000 + 4;
    ifo[time..time + 4].copy_from_slice(&[0x99, 0x59, 0x59, 0x40]);
    assert_eq!(
        dvd_title_set_duration(&ifo),
        Some(Duration::from_secs(99 * 3600 + 59 * 60 + 59))
    );

    // Every play item of length 5 -- its name and nothing more -- so each
    // starts where the last one's name ends, and its times are read from
    // the items after it: the most items a file can pack.
    let len = usize::try_from(MAX_PLAYLIST_BYTES).unwrap();
    let mut playlist: Vec<u8> = b"MPLS"
        .iter()
        .copied()
        .chain([0; 22])
        .chain(
            [0x00, 0x05, b'1', b'2', b'3', b'4', b'5']
                .into_iter()
                .cycle(),
        )
        .take(len)
        .collect();
    playlist[8..12].copy_from_slice(&16u32.to_be_bytes());
    playlist[22..24].copy_from_slice(&u16::MAX.to_be_bytes());
    let read = blu_ray_playlist(&playlist).expect("every item reads");
    assert_eq!(read.clips.len(), usize::from(u16::MAX));
}

#[test]
fn a_playback_time_is_read_to_the_frame() {
    let cases: [([u8; 4], Option<Duration>); 6] = [
        // 1:23:45 and 12 frames at 25 fps.
        (
            [0x01, 0x23, 0x45, 0x52],
            Some(Duration::from_millis(5_025_480)),
        ),
        // 15 frames at 30 fps.
        ([0x00, 0x00, 0x01, 0xD5], Some(Duration::from_millis(1_500))),
        // No frame rate: the frames are not counted.
        ([0x02, 0x00, 0x00, 0x12], Some(Duration::from_secs(7200))),
        ([0x0A, 0x00, 0x00, 0x40], None),
        ([0x00, 0x60, 0x00, 0x40], None),
        ([0x00, 0x00, 0x60, 0x40], None),
    ];
    for (bytes, expected) in cases {
        assert_eq!(playback_time(&bytes), expected, "{bytes:02x?}");
    }
}

proptest! {
    /// No bytes make either parser panic -- a disc is read as found --
    /// whether or not they open with the header each parser looks for.
    #[test]
    fn parsing_any_bytes_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..4096)) {
        let _ = dvd_title_set_duration(&bytes);
        let _ = blu_ray_playlist(&bytes);
        let mut ifo = b"DVDVIDEO-VTS".to_vec();
        ifo.extend_from_slice(&bytes);
        let _ = dvd_title_set_duration(&ifo);
        let mut mpls = b"MPLS0200".to_vec();
        mpls.extend_from_slice(&bytes);
        let _ = blu_ray_playlist(&mpls);
    }

    /// What a fixture writes, the parser reads: an IFO's longest chain, and
    /// a playlist's clips and total.
    #[test]
    fn a_written_ifo_and_playlist_read_back(
        chains in prop::collection::vec(0u64..(99 * 3600), 1..6),
        items in prop::collection::vec((0u32..100_000, 0u32..20_000, 0u32..20_000), 1..8),
    ) {
        let chains: Vec<Duration> = chains.into_iter().map(Duration::from_secs).collect();
        let longest = chains.iter().max().copied().filter(|d| !d.is_zero());
        prop_assert_eq!(dvd_title_set_duration(&super::fixtures::ifo(&chains)), longest);

        let named: Vec<(String, u32, u32)> = items
            .iter()
            .map(|(clip, a, b)| (format!("{clip:05}"), ticks(*a.min(b)), ticks(*a.max(b))))
            .collect();
        let borrowed: Vec<(&str, u32, u32)> =
            named.iter().map(|(clip, a, b)| (clip.as_str(), *a, *b)).collect();
        let playlist = blu_ray_playlist(&mpls(&borrowed)).unwrap();
        let secs: u64 = named.iter().map(|(_, a, b)| u64::from((b - a) / 45_000)).sum();
        prop_assert_eq!(playlist.duration, Duration::from_secs(secs));
        prop_assert_eq!(
            playlist.clips,
            named.into_iter().map(|(clip, _, _)| clip).collect::<Vec<_>>()
        );
    }

    /// An IFO whose pointers point anywhere -- inside it, at its end, past
    /// it, at the largest values their widths hold -- is read without a
    /// panic, and any duration it yields is one four BCD bytes can spell.
    #[test]
    fn an_ifo_with_wild_pointers_reads_safely(
        sector in prop_oneof![Just(0u32), Just(1), Just(2), 0u32..8, Just(u32::MAX)],
        chains in prop_oneof![Just(0u16), 1u16..8, Just(u16::MAX)],
        offsets in prop::collection::vec(
            prop_oneof![0u32..64, 2040u32..2100, 4000u32..5000, Just(u32::MAX)],
            0..8,
        ),
        len in prop_oneof![0usize..0xD0, 0xD0usize..2100, 2100usize..6000],
        filler in any::<u8>(),
    ) {
        let mut ifo = vec![filler; len.max(12)];
        ifo[..12].copy_from_slice(b"DVDVIDEO-VTS");
        let mut put = |at: usize, bytes: &[u8]| {
            if let Some(slot) = ifo.get_mut(at..at + bytes.len()) {
                slot.copy_from_slice(bytes);
            }
        };
        put(0xCC, &sector.to_be_bytes());
        let table = sector as usize * DVD_SECTOR_BYTES;
        put(table, &chains.to_be_bytes());
        for (at, offset) in offsets.iter().enumerate() {
            put(table + 8 + 8 * at + 4, &offset.to_be_bytes());
        }
        if let Some(longest) = dvd_title_set_duration(&ifo) {
            prop_assert!(longest < Duration::from_secs(100 * 3600));
            prop_assert!(!longest.is_zero());
        }
    }

    /// A playlist whose play list starts, counts and lengths point anywhere
    /// is read without a panic, and whatever it yields names each play item
    /// it read by five digits, never more items than it counts.
    #[test]
    fn a_playlist_with_wild_pointers_reads_safely(
        start in prop_oneof![0u32..16, 16u32..200, 200u32..400, Just(u32::MAX)],
        items in prop_oneof![Just(0u16), 1u16..6, Just(u16::MAX)],
        lengths in prop::collection::vec(prop_oneof![Just(0u16), 18u16..24, Just(u16::MAX)], 0..6),
        len in prop_oneof![0usize..16, 16usize..200, 200usize..600],
        digits in any::<bool>(),
    ) {
        let mut playlist = vec![if digits { b'7' } else { 0 }; len.max(4)];
        playlist[..4].copy_from_slice(b"MPLS");
        let mut put = |at: usize, bytes: &[u8]| {
            if let Some(slot) = playlist.get_mut(at..at + bytes.len()) {
                slot.copy_from_slice(bytes);
            }
        };
        put(8, &start.to_be_bytes());
        let list = start as usize;
        put(list.saturating_add(6), &items.to_be_bytes());
        let mut at = list.saturating_add(10);
        for length in &lengths {
            put(at, &length.to_be_bytes());
            at = at.saturating_add(2 + usize::from(*length));
        }
        if let Some(read) = blu_ray_playlist(&playlist) {
            prop_assert!(!read.clips.is_empty());
            prop_assert!(read.clips.len() <= usize::from(items));
            // What it holds is bounded by the file, not by what the file
            // claims: each item read advances at least its length field.
            prop_assert!(read.clips.len() <= playlist.len() / 2);
            for clip in &read.clips {
                prop_assert!(clip.len() == 5 && clip.bytes().all(|b| b.is_ascii_digit()));
            }
        }
    }
}

/// Only the folders the choice needs are listed: a Blu-ray folder that
/// cannot be read and that the main title does not need (`BACKUP/`, `JAR/`)
/// changes nothing, while an unreadable `PLAYLIST/` or `VIDEO_TS/` fails the
/// disc, so its rows are left as they are.
#[cfg(unix)]
#[test]
fn only_a_folder_the_main_title_needs_can_fail_a_disc() {
    use std::os::unix::fs::PermissionsExt;
    let lock = |path: &Path, mode: u32| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let blu_ray = write_blu_ray(
        &root.join("Heat (1995)"),
        &[("00001", 1000), ("00800", 4000)],
        &[("00800.mpls", mpls(&[("00800", 0, ticks(6000))]))],
    );
    for companion in ["BACKUP", "JAR", "AUXDATA"] {
        write_sized(&blu_ray.join(companion).join("00800.mpls"), 64);
        lock(&blu_ray.join(companion), 0o000);
    }
    if std::fs::read_dir(blu_ray.join("BACKUP")).is_ok() {
        for companion in ["BACKUP", "JAR", "AUXDATA"] {
            lock(&blu_ray.join(companion), 0o755);
        }
        eprintln!("skipped: running as root, which ignores file permissions");
        return;
    }

    let found = read(root, &blu_ray, DiscKind::BluRay);
    assert_eq!(names(&found.title), ["00800.m2ts"]);
    assert!(
        !found.failed,
        "an unreadable BACKUP, JAR or AUXDATA is never read"
    );

    lock(&blu_ray.join("PLAYLIST"), 0o000);
    let found = read(root, &blu_ray, DiscKind::BluRay);
    lock(&blu_ray.join("PLAYLIST"), 0o755);
    assert!(found.failed, "the playlists decide the main title");
    assert!(found.title.is_empty());

    let dvd = write_dvd(
        &root.join("Ronin (1998)"),
        &[TitleSet {
            set: 1,
            parts: &[1000],
            duration: Some(100 * MINUTE),
        }],
    );
    lock(&dvd, 0o000);
    let found = read(root, &dvd, DiscKind::Dvd);
    lock(&dvd, 0o755);
    assert!(found.failed);
    for companion in ["BACKUP", "JAR", "AUXDATA"] {
        lock(&blu_ray.join(companion), 0o755);
    }
}

/// A one-disc DVD of `size` bytes in `folder`, playing `VTS_01_1.VOB`.
fn one_disc(folder: &Path, size: usize) -> PathBuf {
    write_dvd(
        folder,
        &[TitleSet {
            set: 1,
            parts: &[size],
            duration: Some(90 * MINUTE),
        }],
    )
}

fn source(root: &Path, disc: &Path, kind: DiscKind) -> SourceRead {
    read_source(root, disc, kind, &PathPolicy::default())
}

/// The discs of a set of one film are one source (decision D234-7): each
/// disc's main title in disc order, whichever disc is read, and whatever
/// kind each disc is.
#[test]
fn the_discs_of_a_set_are_one_source_in_disc_order() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let heat = root.join("Heat (1995)");
    let disc_2 = write_dvd(
        &heat.join("Disc 2"),
        &[TitleSet {
            set: 1,
            parts: &[1000, 500],
            duration: Some(80 * MINUTE),
        }],
    );
    let disc_1 = write_blu_ray(
        &heat.join("DISC1"),
        &[("00800", 4000)],
        &[("00800.mpls", mpls(&[("00800", 0, ticks(5000))]))],
    );
    // Another film's discs, beside and inside, are none of it.
    one_disc(&root.join("Ronin (1998)/Disc 1"), 800);
    one_disc(&heat.join("Extras Disc"), 800);

    let expected = [
        disc_1.join("STREAM/00800.m2ts"),
        disc_2.join("VTS_01_1.VOB"),
        disc_2.join("VTS_01_2.VOB"),
    ];
    for (disc, kind) in [(&disc_1, DiscKind::BluRay), (&disc_2, DiscKind::Dvd)] {
        assert_eq!(
            source(root, disc, kind),
            SourceRead {
                files: expected.to_vec(),
                failed: false,
            },
            "{}",
            disc.display()
        );
    }
    assert_eq!(part_in(&expected, &disc_2.join("VTS_01_1.VOB")), Some(2));
}

/// A set that is not a whole run from disc 1 -- a disc missing, two discs
/// claiming one number -- is not one film told whole, so each disc is its own
/// source; a disc folder whose disc plays nothing is no disc of it.
#[test]
fn a_set_missing_a_disc_or_repeating_one_is_a_source_per_disc() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();

    let gapped = root.join("Heat (1995)");
    let first = one_disc(&gapped.join("Disc 1"), 1000);
    let third = one_disc(&gapped.join("Disc 3"), 1000);
    assert_eq!(
        source(root, &third, DiscKind::Dvd).files,
        [third.join("VTS_01_1.VOB")]
    );
    assert_eq!(
        source(root, &first, DiscKind::Dvd).files,
        [first.join("VTS_01_1.VOB")]
    );
    // A second disc with nothing to play does not fill the gap.
    std::fs::create_dir_all(gapped.join("Disc 2/VIDEO_TS")).unwrap();
    assert_eq!(
        source(root, &third, DiscKind::Dvd).files,
        [third.join("VTS_01_1.VOB")]
    );
    // One that plays does.
    let second = one_disc(&gapped.join("Disc 2"), 1000);
    assert_eq!(source(root, &third, DiscKind::Dvd).files.len(), 3);
    assert_eq!(
        source(root, &second, DiscKind::Dvd).files[1],
        second.join("VTS_01_1.VOB")
    );

    let repeated = root.join("Ronin (1998)");
    let disc = one_disc(&repeated.join("Disc 1"), 1000);
    one_disc(&repeated.join("CD1"), 1000);
    one_disc(&repeated.join("Disc 2"), 1000);
    assert_eq!(
        source(root, &disc, DiscKind::Dvd).files,
        [disc.join("VTS_01_1.VOB")]
    );
}

/// A set whose folder cannot be listed, or one of whose discs cannot be
/// read, is not read: which part each file is depends on every disc before
/// it.
#[cfg(unix)]
#[test]
fn a_set_one_of_whose_discs_cannot_be_read_is_not_read() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let heat = root.join("Heat (1995)");
    let first = one_disc(&heat.join("Disc 1"), 1000);
    let second = one_disc(&heat.join("Disc 2"), 1000);
    std::fs::set_permissions(&second, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read_dir(&second).is_ok() {
        std::fs::set_permissions(&second, std::fs::Permissions::from_mode(0o755)).unwrap();
        eprintln!("skipped: running as root, which ignores file permissions");
        return;
    }
    let found = source(root, &first, DiscKind::Dvd);
    std::fs::set_permissions(&second, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        found,
        SourceRead {
            files: Vec::new(),
            failed: true
        }
    );
}

/// A DVD title set's IFO is `VTS_nn_0.IFO`, in any case, `nn` two digits
/// from 01: the disc's own `VIDEO_TS.IFO`, a title set's menu or part, and
/// its `.BUP` backup describe no title set.
#[test]
fn a_title_sets_ifo_is_named_vts_nn_0_in_any_case() {
    for (name, set) in [
        ("VTS_01_0.IFO", Some(1)),
        ("vts_02_0.ifo", Some(2)),
        ("Vts_99_0.Ifo", Some(99)),
        ("VIDEO_TS.IFO", None),
        ("VTS_00_0.IFO", None),
        ("VTS_1_0.IFO", None),
        ("VTS_001_0.IFO", None),
        ("VTS_AB_0.IFO", None),
        ("VTS_01_1.IFO", None),
        ("VTS_01_0.BUP", None),
        ("VTS_01_0.VOB", None),
        ("VTS_01_0.IFO.part", None),
    ] {
        assert_eq!(dvd_ifo_title_set(name), set, "{name}");
    }
}

/// What describes a disc's titles: a title set's IFO directly in a DVD's
/// `VIDEO_TS/`, and a playlist directly in a Blu-ray's `PLAYLIST/` in any
/// case -- not the same names elsewhere on the disc, nor a hidden file such
/// as the `._` sidecar macOS leaves beside a copied one.
#[test]
fn only_a_discs_own_ifos_and_playlists_describe_its_titles() {
    let dvd = Path::new("/library/Heat (1995)/VIDEO_TS");
    for (rel, expected) in [
        ("VTS_01_0.IFO", true),
        ("vts_01_0.ifo", true),
        ("VIDEO_TS.IFO", false),
        ("VTS_01_1.VOB", false),
        ("Extras/VTS_01_0.IFO", false),
    ] {
        assert_eq!(
            is_title_metadata(DiscKind::Dvd, dvd, &dvd.join(rel)),
            expected,
            "DVD {rel}"
        );
    }
    let blu_ray = Path::new("/library/Heat (1995)/BDMV");
    for (rel, expected) in [
        ("PLAYLIST/00800.mpls", true),
        ("playlist/00800.MPLS", true),
        ("PLAYLIST/._00800.mpls", false),
        ("PLAYLIST/00800.clpi", false),
        ("00800.mpls", false),
        ("BACKUP/PLAYLIST/00800.mpls", false),
    ] {
        assert_eq!(
            is_title_metadata(DiscKind::BluRay, blu_ray, &blu_ray.join(rel)),
            expected,
            "Blu-ray {rel}"
        );
    }
}

/// A file is read whole up to its cap and not at all past it; one that is
/// gone, or is no regular file of the library, reads as nothing.
#[cfg(unix)]
#[test]
fn a_capped_read_takes_a_file_up_to_its_cap_and_nothing_past_it() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let path = root.join("VTS_01_0.IFO");
    std::fs::write(&path, b"0123456789").unwrap();
    std::os::unix::fs::symlink(&path, root.join("link.IFO")).unwrap();

    assert_eq!(
        read_capped(root, &path, 10).unwrap().as_deref(),
        Some(&b"0123456789"[..])
    );
    assert_eq!(read_capped(root, &path, 9).unwrap(), None);
    assert_eq!(read_capped(root, &root.join("gone.IFO"), 10).unwrap(), None);
    assert_eq!(read_capped(root, &root.join("link.IFO"), 10).unwrap(), None);
}

/// Grow the file at `path` to `size` bytes, with zeros after what it holds.
fn pad_to(path: &Path, size: u64) {
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_len(size)
        .unwrap();
}

/// A title set's IFO is read up to [`MAX_IFO_BYTES`]: one padded to exactly
/// that still decides the main title by its duration; one a byte larger is
/// no IFO, and the main title is the largest title set.
#[test]
fn an_ifo_past_its_size_cap_is_not_read() {
    for (size, expected) in [
        (MAX_IFO_BYTES, ["VTS_02_1.VOB"]),
        (MAX_IFO_BYTES + 1, ["VTS_01_1.VOB"]),
    ] {
        let dir = TempDir::new().unwrap();
        let root = dir.path();
        let disc = write_dvd(
            &root.join("Heat (1995)"),
            &[
                TitleSet {
                    set: 1,
                    parts: &[4000],
                    duration: Some(10 * MINUTE),
                },
                TitleSet {
                    set: 2,
                    parts: &[1000],
                    duration: Some(170 * MINUTE),
                },
            ],
        );
        pad_to(&disc.join("VTS_02_0.IFO"), size);

        let found = read(root, &disc, DiscKind::Dvd);

        assert_eq!(names(&found.title), expected, "an IFO of {size} bytes");
        assert!(!found.failed);
    }
}

/// A playlist is read up to [`MAX_PLAYLIST_BYTES`]: the film's, padded to
/// exactly that, is still the longest; a byte larger it is passed over for
/// the trailer's.
#[test]
fn a_playlist_past_its_size_cap_is_not_read() {
    for (size, expected) in [
        (MAX_PLAYLIST_BYTES, ["00001.m2ts"]),
        (MAX_PLAYLIST_BYTES + 1, ["00002.m2ts"]),
    ] {
        let dir = TempDir::new().unwrap();
        let root = dir.path();
        let disc = write_blu_ray(
            &root.join("Heat (1995)"),
            &[("00001", 3000), ("00002", 2000)],
            &[
                ("00000.mpls", mpls(&[("00002", 0, ticks(120))])),
                ("00800.mpls", mpls(&[("00001", 0, ticks(6000))])),
            ],
        );
        pad_to(&disc.join("PLAYLIST/00800.mpls"), size);

        let found = read(root, &disc, DiscKind::BluRay);

        assert_eq!(names(&found.title), expected, "a playlist of {size} bytes");
        assert!(!found.failed);
    }
}

/// Reading a disc -- its IFOs, playlists and streams -- and reading the set
/// it is one disc of write nothing into the library (FR-202).
#[test]
fn reading_a_disc_or_its_set_writes_nothing() {
    use crate::library_file::test_support::snapshot;

    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let heat = root.join("Heat (1995)");
    let first = one_disc(&heat.join("Disc 1"), 1000);
    write_blu_ray(
        &heat.join("Disc 2"),
        &[("00001", 3000)],
        &[("00800.mpls", mpls(&[("00001", 0, ticks(6000))]))],
    );
    let before = snapshot(root);

    let dvd = read(root, &first, DiscKind::Dvd);
    let set = source(root, &first, DiscKind::Dvd);

    assert_eq!(names(&dvd.title), ["VTS_01_1.VOB"]);
    assert_eq!(names(&set.files), ["VTS_01_1.VOB", "00001.m2ts"]);
    assert_eq!(snapshot(root), before);
}
