use super::*;

#[test]
fn askpass_without_a_password_fails_quietly() {
    let (alias, prompt) = ("alweice-hub-1", "user@alweice-hub-1's password: ");
    let password = Some("secret".to_string());
    assert_eq!(reply(prompt, password.clone(), alias), password);
    assert_eq!(reply(prompt, None, alias), None);
    assert_eq!(reply("Password: ", None, ""), None);
}
