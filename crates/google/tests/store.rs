use pmail_google::store;

#[test]
fn an_address_written_is_read_back() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("pmail").join("google.json");

    store::write(&path, "ana@gmail.com", "Ana Souza").expect("written");

    assert_eq!(
        store::read(&path).expect("read"),
        Some(store::Kept {
            email: "ana@gmail.com".into(),
            name: "Ana Souza".into()
        })
    );
}

#[test]
fn no_file_is_no_account() {
    let dir = tempfile::tempdir().expect("temp dir");

    assert_eq!(store::read(&dir.path().join("google.json")).expect("read"), None);
}

#[test]
fn a_broken_file_is_an_error() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("google.json");
    std::fs::write(&path, "{").expect("written");

    assert!(store::read(&path).is_err());
}

#[test]
fn a_file_without_a_name_keeps_the_address() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("google.json");
    std::fs::write(&path, r#"{"email":"ana@gmail.com"}"#).expect("written");

    assert_eq!(store::read(&path).expect("read").map(|k| k.name), Some(String::new()));
}
