use std::fs;

use super::smoke::{has_console_policy, host_and_path, version_matches};
use super::*;

/// A repo root holding only the two version files, at `version`.
fn root_at(version: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("web")).unwrap();
    fs::write(
        dir.path().join("Cargo.toml"),
        format!("[workspace]\nmembers = []\n\n[workspace.package]\nversion = \"{version}\"\n"),
    )
    .unwrap();
    fs::write(
        dir.path().join("web").join("package.json"),
        format!("{{\"name\": \"web\", \"version\": \"{version}\"}}"),
    )
    .unwrap();
    dir
}

#[test]
fn verify_accepts_a_matching_tag() {
    let root = root_at("0.3.1");
    assert_eq!(verify_tag("v0.3.1", root.path()).unwrap(), "0.3.1");
}

#[test]
fn verify_rejects_other_tag_forms() {
    let root = root_at("0.3.1");
    for tag in [
        "v0.3",
        "0.3.1",
        "v0.3.1-rc1",
        "desktop-v0.3.1",
        "v0.3.1.0",
        "V0.3.1",
    ] {
        let err = verify_tag(tag, root.path()).unwrap_err();
        assert!(
            err.contains("is not v<major>.<minor>.<patch>"),
            "{tag}: {err}"
        );
    }
}

#[test]
fn verify_rejects_versions_that_differ() {
    let root = root_at("0.3.1");
    let err = verify_tag("v0.3.2", root.path()).unwrap_err();
    assert!(err.contains("does not match the version 0.3.1"), "{err}");

    let package = root.path().join("web").join("package.json");
    fs::write(&package, "{\"version\": \"0.3.2\"}").unwrap();
    for tag in ["v0.3.1", "v0.3.2"] {
        let err = verify_tag(tag, root.path()).unwrap_err();
        assert!(err.contains("Versions differ"), "{tag}: {err}");
    }
}

#[test]
fn verify_the_repo_itself() {
    let version = version::check_versions(&repo_root()).unwrap();
    assert_eq!(
        verify_tag(&format!("v{version}"), &repo_root()).unwrap(),
        version
    );
}

fn published(tags: &[&str]) -> String {
    let list: Vec<_> = tags
        .iter()
        .map(|t| serde_json::json!({ "tagName": t }))
        .collect();
    serde_json::Value::Array(list).to_string()
}

#[test]
fn latest_only_when_larger_than_every_published_version() {
    assert!(is_latest("0.3.1", &published(&[])).unwrap());
    assert!(is_latest("0.3.1", &published(&["v0.1.0", "v0.3.0"])).unwrap());
    assert!(!is_latest("0.3.1", &published(&["v0.1.0", "v0.4.0"])).unwrap());
    assert!(!is_latest("0.3.1", &published(&["v1.0.0"])).unwrap());
    // Numbers, not text.
    assert!(is_latest("0.10.0", &published(&["v0.9.9"])).unwrap());
    assert!(!is_latest("0.9.9", &published(&["v0.10.0"])).unwrap());
}

#[test]
fn latest_ignores_its_own_tag_and_other_tags() {
    // Its own tag: a re-run after the Release was published.
    assert!(is_latest("0.3.1", &published(&["v0.3.1", "v0.1.0"])).unwrap());
    assert!(
        is_latest(
            "0.3.1",
            &published(&["desktop-v1.0.0", "v9.0.0-rc1", "nightly", "v0.2.0"])
        )
        .unwrap()
    );
    assert!(is_latest("v0.3.1", "[]").is_err());
    assert!(is_latest("0.3.1", "{}").is_err());
}

#[test]
fn sha256sums_leave_out_the_sums_and_its_signature() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("install.sh"), b"b").unwrap();
    fs::write(dir.path().join("SHA256SUMS"), b"old").unwrap();
    fs::write(dir.path().join("SHA256SUMS.sig"), b"old signature").unwrap();
    fs::write(dir.path().join("alweice-web.tar.gz"), b"a").unwrap();
    fs::write(dir.path().join("Zeta"), b"a").unwrap();
    let text = sha256sums(dir.path()).unwrap();
    assert_eq!(
        text,
        "ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb  Zeta\n\
         ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb  alweice-web.tar.gz\n\
         3e23e8160039594a33894f6564e1b1348bbd7a0088d42c4acb73eeaed59c009d  install.sh\n"
    );
    // What install and the scripts read back.
    let sums = hub_client::release::parse_sha256sums(&text).unwrap();
    assert_eq!(sums.len(), 3);
}

#[test]
fn sha256sums_of_an_empty_folder_fail() {
    let dir = tempfile::tempdir().unwrap();
    assert!(sha256sums(dir.path()).is_err());
}

const SUMS: &[u8] =
    b"ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb  install.sh\n";

/// A test key from a fixed seed, and its public key.
fn test_key(seed: u8) -> (SigningKey, [u8; 32]) {
    let key = SigningKey::from_bytes(&[seed; 32]);
    let public = key.verifying_key().to_bytes();
    (key, public)
}

/// PKCS#8 v2, as `ed25519-dalek` writes it.
fn pem_v2(key: &SigningKey) -> String {
    use ed25519_dalek::pkcs8::EncodePrivateKey;
    use ed25519_dalek::pkcs8::spki::der::pem::LineEnding;
    key.to_pkcs8_pem(LineEnding::LF).unwrap().to_string()
}

/// PKCS#8 v1, as `openssl genpkey -algorithm ed25519` writes it.
fn pem_v1(seed: u8) -> String {
    let mut der = vec![
        0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20,
    ];
    der.extend_from_slice(&[seed; 32]);
    format!(
        "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
        BASE64.encode(der)
    )
}

fn v(text: &str) -> Version {
    Version::parse(text).unwrap()
}

#[test]
fn sign_output_verifies_with_hub_client() {
    let (key, public) = test_key(7);
    let text = sign("0.4.0", SUMS, &pem_v2(&key), &public).unwrap();
    assert_eq!(text.len(), 89, "{text:?}");
    assert!(text.ends_with('\n'));
    let encoded = &text[..88];
    assert!(encoded.ends_with("=="), "{encoded}");
    assert!(
        encoded
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'='),
        "{encoded}"
    );
    assert_eq!(
        hub_client::release::verify_sums_signature_with(Some(public), &v("0.4.0"), SUMS, &text),
        Ok(())
    );
}

#[test]
fn signature_covers_version_and_sums() {
    use hub_client::release::{SignatureError, verify_sums_signature_with};
    let (key, public) = test_key(7);
    let text = sign("0.4.0", SUMS, &pem_v2(&key), &public).unwrap();
    assert_eq!(
        verify_sums_signature_with(Some(public), &v("0.4.1"), SUMS, &text),
        Err(SignatureError::Mismatch)
    );
    let mut changed = SUMS.to_vec();
    changed[0] ^= 1;
    assert_eq!(
        verify_sums_signature_with(Some(public), &v("0.4.0"), &changed, &text),
        Err(SignatureError::Mismatch)
    );
}

#[test]
fn sign_fails_when_the_key_does_not_match() {
    let (key, _) = test_key(7);
    let (_, other_public) = test_key(8);
    let err = sign("0.4.0", SUMS, &pem_v2(&key), &other_public).unwrap_err();
    assert!(err.contains("does not verify"), "{err}");
    // A public key that is not a valid point does not verify either.
    let not_a_point = (0..=255u8)
        .map(|b| {
            let mut bytes = [0u8; 32];
            bytes[0] = b;
            bytes
        })
        .find(|bytes| VerifyingKey::from_bytes(bytes).is_err())
        .expect("some y does not decode to a point");
    let err = sign("0.4.0", SUMS, &pem_v2(&key), &not_a_point).unwrap_err();
    assert!(err.contains("does not verify"), "{err}");
}

#[test]
fn sign_release_checks_against_the_built_in_key() {
    let (key, _) = test_key(7);
    let err = sign_release("0.4.0", SUMS, &pem_v2(&key)).unwrap_err();
    assert!(err.contains("does not verify"), "{err}");
}

#[test]
fn signing_key_must_be_set() {
    for value in [None, Some(""), Some("  \n\t "), Some("\r\n")] {
        let err = signing_key_text(value).unwrap_err();
        assert!(
            err.contains("UPDATE_SIGNING_KEY is not set"),
            "{value:?}: {err}"
        );
    }
    assert_eq!(signing_key_text(Some("\n key \n")).unwrap(), "key");
}

#[test]
fn sign_rejects_a_key_that_is_not_pkcs8_pem() {
    let (_, public) = test_key(7);
    let public_pem = "-----BEGIN PUBLIC KEY-----\n\
                      MCowBQYDK2VwAyEA0NGF6Jvmnb8kmV7WNX8sFTtlwZ6A4cOju+wa/6BLUys=\n\
                      -----END PUBLIC KEY-----\n";
    for (input, secret) in [("not a pem", "not a pem"), (public_pem, "MCowBQYD")] {
        let err = sign("0.4.0", SUMS, input, &public).unwrap_err();
        assert!(err.contains("PKCS#8"), "{err}");
        assert!(!err.contains(secret), "{err}");
    }
}

#[test]
fn sign_accepts_the_usual_pem_forms() {
    let (key, public) = test_key(9);
    let v2 = pem_v2(&key);
    let forms = [
        pem_v1(9),
        v2.clone(),
        format!("{v2}\n"),
        v2.replace('\n', "\r\n"),
    ];
    for pem in forms {
        let text = sign("0.4.0", SUMS, &pem, &public).unwrap_or_else(|e| panic!("{pem:?}: {e}"));
        assert_eq!(
            hub_client::release::verify_sums_signature_with(Some(public), &v("0.4.0"), SUMS, &text),
            Ok(()),
            "{pem:?}"
        );
    }
}

#[test]
fn sign_needs_a_plain_version() {
    let (key, public) = test_key(7);
    let pem = pem_v2(&key);
    for version in ["v0.4.0", "0.4", "01.4.0"] {
        let err = sign(version, SUMS, &pem, &public).unwrap_err();
        assert_eq!(err, version::check_arg(version).unwrap_err(), "{version}");
    }
}

#[test]
fn pages_site_holds_the_two_scripts_an_index_and_latest_json() {
    let scripts = tempfile::tempdir().unwrap();
    fs::write(scripts.path().join("install.ps1"), "ps1").unwrap();
    fs::write(scripts.path().join("install.sh"), "sh").unwrap();
    fs::write(scripts.path().join("other.txt"), "no").unwrap();
    let out = tempfile::tempdir().unwrap();
    let site = out.path().join("site");
    pages_site(scripts.path(), &site, "0.4.0").unwrap();
    let mut names: Vec<_> = fs::read_dir(&site)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["index.html", "install.ps1", "install.sh", "latest.json"]
    );
    let latest = fs::read(site.join("latest.json")).unwrap();
    assert_eq!(latest, br#"{"version":"0.4.0"}"#);
    let json: serde_json::Value = serde_json::from_slice(&latest).unwrap();
    assert_eq!(
        Version::parse(json["version"].as_str().unwrap()),
        Some(v("0.4.0"))
    );
    assert_eq!(fs::read_to_string(site.join("install.ps1")).unwrap(), "ps1");
    assert_eq!(fs::read_to_string(site.join("install.sh")).unwrap(), "sh");
    assert!(
        fs::read_to_string(site.join("index.html"))
            .unwrap()
            .contains(README_URL)
    );
    // Not into a folder that already holds something.
    assert!(pages_site(scripts.path(), &site, "0.4.0").is_err());
}

#[test]
fn pages_site_needs_both_scripts() {
    let scripts = tempfile::tempdir().unwrap();
    fs::write(scripts.path().join("install.ps1"), "ps1").unwrap();
    let out = tempfile::tempdir().unwrap();
    assert!(pages_site(scripts.path(), &out.path().join("site"), "0.4.0").is_err());
}

#[test]
fn pages_site_needs_a_plain_version() {
    let scripts = tempfile::tempdir().unwrap();
    fs::write(scripts.path().join("install.ps1"), "ps1").unwrap();
    fs::write(scripts.path().join("install.sh"), "sh").unwrap();
    let out = tempfile::tempdir().unwrap();
    let site = out.path().join("site");
    let err = pages_site(scripts.path(), &site, "v0.4.0").unwrap_err();
    assert_eq!(err, version::check_arg("v0.4.0").unwrap_err());
    assert!(
        !site.exists(),
        "--out must not be created for a bad version"
    );

    let args: Vec<String> = [
        "pages-site",
        "--scripts",
        scripts.path().to_str().unwrap(),
        "--out",
        site.to_str().unwrap(),
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    assert_eq!(dispatch(&args).unwrap_err(), USAGE);
    assert!(!site.exists());
}

fn workflow_text(name: &str) -> String {
    fs::read_to_string(repo_root().join(".github").join("workflows").join(name)).unwrap()
}

/// The pages job gives pages-site the tag's version, without the v.
#[test]
fn release_yml_gives_pages_site_the_version() {
    let text = workflow_text("release.yml");
    let lines: Vec<_> = text.lines().filter(|l| l.contains("pages-site")).collect();
    assert!(!lines.is_empty(), "release.yml must call pages-site");
    for line in lines {
        assert!(
            line.contains(r#"--version "${GITHUB_REF_NAME#v}""#),
            "{line}"
        );
    }
}

#[test]
fn smoke_helpers() {
    assert!(version_matches("alweice-hub 0.3.1\n", "0.3.1"));
    assert!(!version_matches("alweice-hub 0.3.10\n", "0.3.1"));
    assert!(!version_matches("", "0.3.1"));
    assert_eq!(
        host_and_path("http://127.0.0.1:9/api/auth/state"),
        Some(("127.0.0.1:9", "/api/auth/state"))
    );
    assert_eq!(host_and_path("https://x/"), None);
    assert!(has_console_policy(
        b"<x consoleAllocationPolicy=\"detached\"/>"
    ));
    assert!(!has_console_policy(b"<x/>"));
}

/// The production base the workflow renders the scripts with is the one the executable has.
#[test]
fn release_yml_uses_the_production_base() {
    let text = fs::read_to_string(
        repo_root()
            .join(".github")
            .join("workflows")
            .join("release.yml"),
    )
    .unwrap();
    assert!(
        text.contains(&format!(
            "--base {}",
            hub_client::release::PRODUCTION_RELEASE_BASE
        )),
        "release.yml must render the scripts with PRODUCTION_RELEASE_BASE"
    );
}

fn workflow_yaml(name: &str) -> yaml_rust2::Yaml {
    yaml_rust2::YamlLoader::load_from_str(&workflow_text(name))
        .unwrap()
        .remove(0)
}

fn has_signing_key(env: &yaml_rust2::Yaml) -> bool {
    !env["UPDATE_SIGNING_KEY"].is_badvalue()
}

fn run_text(step: &yaml_rust2::Yaml) -> &str {
    step["run"].as_str().unwrap_or("")
}

/// The signing key reaches one step only: the publish step that runs the xtask built before it,
/// with no action and no cargo.
#[test]
fn only_the_sign_step_gets_the_signing_key() {
    let text = workflow_text("release.yml");
    assert_eq!(text.matches("secrets.UPDATE_SIGNING_KEY").count(), 1);
    let doc = workflow_yaml("release.yml");
    assert!(!has_signing_key(&doc["env"]), "top-level env");

    let mut holders = Vec::new();
    for (job_name, job) in doc["jobs"].as_hash().unwrap() {
        let job_name = job_name.as_str().unwrap();
        assert!(!has_signing_key(&job["env"]), "env of job {job_name}");
        let steps = job["steps"].as_vec().map(Vec::as_slice).unwrap_or(&[]);
        for (i, step) in steps.iter().enumerate() {
            if has_signing_key(&step["env"]) {
                holders.push((job_name, i, step, steps));
            }
        }
    }
    let [(job_name, i, step, steps)] = holders.as_slice() else {
        panic!("{} steps hold UPDATE_SIGNING_KEY, not 1", holders.len());
    };
    assert_eq!(*job_name, "publish");
    assert!(step["uses"].is_badvalue(), "the sign step runs no action");
    let run = run_text(step);
    assert!(run.contains("target/debug/xtask release sign"), "{run}");
    assert!(!run.contains("cargo"), "{run}");
    assert!(
        steps[..*i]
            .iter()
            .any(|s| run_text(s).contains("cargo build --locked -p xtask")),
        "xtask is built in publish before the sign step"
    );

    assert!(!workflow_text("ci.yml").contains("UPDATE_SIGNING_KEY"));
}

/// SHA256SUMS.sig is one of the files a published Release must hold, and every run uploads it
/// again.
#[test]
fn release_yml_publishes_the_signature() {
    let doc = workflow_yaml("release.yml");
    let steps = doc["jobs"]["publish"]["steps"].as_vec().unwrap();
    let check = steps
        .iter()
        .find(|s| s["name"].as_str() == Some("Publish when every file is there"))
        .expect("the publish step");
    assert!(run_text(check).contains("SHA256SUMS.sig"));
    assert!(steps.iter().any(|s| {
        let run = run_text(s);
        run.contains("gh release upload")
            && run.contains("SHA256SUMS.sig")
            && run.contains("--clobber")
    }));
}
