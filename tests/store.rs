use ppg_server::store::{Role, Store};

fn store() -> Store {
    let s = Store::memory().unwrap();
    s.create_user("anna", "correct horse 1", false).unwrap();
    s.create_user("root", "correct horse 2", true).unwrap();
    s.create_project("tell", "Tell Sultan").unwrap();
    s
}

#[test]
fn passwords() {
    let s = store();
    assert_eq!(s.verify("anna", "correct horse 1").unwrap().name, "anna");
    assert!(s.verify("anna", "correct horse 2").is_none());
    assert!(s.verify("nobody", "correct horse 1").is_none());
    assert!(s.create_user("bea", "short", false).is_err());
    assert!(s.create_user("../x", "correct horse 3", false).is_err());
    assert!(s.create_user("anna", "correct horse 3", false).is_err());
}

#[test]
fn a_session_ends_with_logout_reset_and_delete() {
    let s = store();
    let id = s.verify("anna", "correct horse 1").unwrap().id;
    let a = s.new_session(id).unwrap();
    assert_eq!(s.session(&a).unwrap().name, "anna");
    assert!(s.session("guess").is_none());
    s.end_session(&a);
    assert!(s.session(&a).is_none());
    let (b, token) = (s.new_session(id).unwrap(), s.new_token(id).unwrap());
    assert_eq!(s.by_token(&token).unwrap().name, "anna");
    s.set_password("anna", "another password").unwrap();
    assert!(s.session(&b).is_none() && s.by_token(&token).is_none());
    let c = s.new_session(id).unwrap();
    s.delete_user("anna").unwrap();
    assert!(s.session(&c).is_none());
}

#[test]
fn roles() {
    let s = store();
    let anna = s.verify("anna", "correct horse 1").unwrap();
    let root = s.verify("root", "correct horse 2").unwrap();
    assert_eq!(s.role(&anna, "tell"), None);
    assert!(s.projects_for(&anna).is_empty());
    assert_eq!(s.role(&root, "tell"), Some(Role::Editor));
    assert_eq!(s.role(&root, "missing"), None);
    s.set_member("tell", "anna", Some(Role::Viewer)).unwrap();
    assert_eq!(s.role(&anna, "tell"), Some(Role::Viewer));
    assert_eq!(s.projects_for(&anna)[0].title, "Tell Sultan");
    s.set_member("tell", "anna", None).unwrap();
    assert_eq!(s.role(&anna, "tell"), None);
    assert!(s.set_member("tell", "nobody", Some(Role::Viewer)).is_err());
    s.set_member("tell", "anna", Some(Role::Editor)).unwrap();
    s.delete_project("tell").unwrap();
    assert_eq!(s.role(&anna, "tell"), None);
}

#[test]
fn a_login_overtaken_by_a_reset_gives_no_session() {
    let s = store();
    let (user, seen) = s.check("anna", "correct horse 1").unwrap();
    s.set_password("anna", "another password").unwrap();
    assert!(s.session_for(user.id, &seen).is_err());
}
