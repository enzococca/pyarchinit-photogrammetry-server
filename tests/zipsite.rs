use std::io::{Cursor, Write};

use ppg_server::zipsite::{unpack, Limits};
use zip::write::SimpleFileOptions;

fn zip(files: &[(&str, &[u8])]) -> Cursor<Vec<u8>> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in files {
        z.start_file(*name, SimpleFileOptions::default()).unwrap();
        z.write_all(data).unwrap();
    }
    let mut c = z.finish().unwrap();
    c.set_position(0);
    c
}

const SITE: &[(&str, &[u8])] = &[("index.html", b"v1"), ("site.json", b"{}"), ("app/main.js", b"x")];
const LIMITS: Limits = Limits { files: 100, bytes: 10_000 };

#[test]
fn a_site_takes_its_place_and_a_single_top_folder_is_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("tell");
    unpack(zip(SITE), &dest, LIMITS).unwrap();
    assert_eq!(std::fs::read(dest.join("app/main.js")).unwrap(), b"x");
    unpack(zip(&[("site/index.html", b"v2"), ("site/site.json", b"{}")]), &dest, LIMITS).unwrap();
    assert_eq!(std::fs::read(dest.join("index.html")).unwrap(), b"v2");
    assert!(!dest.join("app").exists());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn bad_zips_are_refused_and_the_old_site_stays() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("sites/tell");
    unpack(zip(SITE), &dest, LIMITS).unwrap();
    let big = vec![0u8; 20_000];
    let many: Vec<(String, &[u8])> = (0..200).map(|k| (format!("f{k}"), b"" as &[u8])).collect();
    let many: Vec<(&str, &[u8])> = many.iter().map(|(n, d)| (n.as_str(), *d)).collect();
    let bad: Vec<Cursor<Vec<u8>>> = vec![
        zip(&[("index.html", b"x"), ("site.json", b"{}"), ("../escape", b"x")]),
        zip(&[("index.html", b"x"), ("site.json", b"{}"), ("/etc/escape", b"x")]),
        zip(&[("index.html", b"x"), ("site.json", b"{}"), ("big", &big)]),
        zip(&many),
        zip(&[("index.html", b"x")]),
        Cursor::new(b"not a zip".to_vec()),
    ];
    for z in bad {
        assert!(unpack(z, &dest, LIMITS).is_err());
    }
    assert_eq!(std::fs::read(dest.join("index.html")).unwrap(), b"v1");
    assert!(!dir.path().join("sites/escape").exists() && !dir.path().join("escape").exists());
    assert_eq!(std::fs::read_dir(dir.path().join("sites")).unwrap().count(), 1);
}

#[test]
fn a_link_in_the_zip_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for name in ["index.html", "site.json"] {
        z.start_file(name, SimpleFileOptions::default()).unwrap();
        z.write_all(b"x").unwrap();
    }
    z.add_symlink("passwd", "/etc/passwd", SimpleFileOptions::default()).unwrap();
    let mut c = z.finish().unwrap();
    c.set_position(0);
    assert!(unpack(c, &dir.path().join("tell"), LIMITS).is_err());
}

#[test]
fn what_the_mac_adds_to_a_zip_is_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("tell");
    let z = zip(&[("site/index.html", b"x"), ("site/site.json", b"{}"), ("__MACOSX/site/._index.html", b"x")]);
    unpack(z, &dest, LIMITS).unwrap();
    assert!(dest.join("index.html").is_file() && !dest.join("__MACOSX").exists());
}
