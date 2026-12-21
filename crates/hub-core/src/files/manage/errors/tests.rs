use super::*;

fn mapped(e: io::Error) -> (&'static str, StatusCode, String) {
    let item = ItemError::from_io(&e);
    (item.code_str(), item.status(), item.message)
}

#[test]
fn io_errors_map_to_item_codes() {
    assert_eq!(
        mapped(io::Error::from(io::ErrorKind::NotFound)),
        (
            "ITEM_GONE",
            StatusCode::NOT_FOUND,
            "This item is no longer here.".into()
        )
    );
    for kind in [
        io::ErrorKind::PermissionDenied,
        io::ErrorKind::ReadOnlyFilesystem,
    ] {
        assert_eq!(
            mapped(io::Error::from(kind)),
            (
                "PERMISSION_DENIED",
                StatusCode::BAD_REQUEST,
                "permission denied".into()
            )
        );
    }
    for kind in [io::ErrorKind::StorageFull, io::ErrorKind::QuotaExceeded] {
        assert_eq!(
            mapped(io::Error::from(kind)),
            (
                "DISK_FULL",
                StatusCode::INSUFFICIENT_STORAGE,
                "disk is full".into()
            )
        );
    }
    let (code, status, message) = mapped(io::Error::other("the disk caught fire"));
    assert_eq!(
        (code, status),
        ("FAILED", StatusCode::INTERNAL_SERVER_ERROR)
    );
    assert!(message.contains("the disk caught fire"), "{message}");
}

#[cfg(windows)]
#[test]
fn a_sharing_violation_is_in_use() {
    assert_eq!(
        mapped(io::Error::from_raw_os_error(32)),
        (
            "IN_USE",
            StatusCode::CONFLICT,
            "in use by another program".into()
        )
    );
}

#[test]
fn fixed_codes_have_their_status() {
    let cases = [
        (
            ItemError::skipped_new_conflict(),
            "SKIPPED_NEW_CONFLICT",
            StatusCode::CONFLICT,
        ),
        (
            ItemError::no_trash(),
            "NO_TRASH",
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
        (
            ItemError::new(ItemCode::PathLocked, "Hub needs this folder."),
            "PATH_LOCKED",
            StatusCode::FORBIDDEN,
        ),
    ];
    for (item, code, status) in cases {
        assert_eq!((item.code_str(), item.status()), (code, status));
        let api = item.clone().into_api();
        assert_eq!(
            (api.status, api.code, api.message),
            (status, code, item.message)
        );
    }
}

#[test]
fn size_mismatch_is_failed_and_recognised() {
    let e = ItemError::size_mismatch();
    assert_eq!(e.code_str(), "FAILED");
    assert!(e.is_size_mismatch());
    assert!(!ItemError::new(ItemCode::Failed, "other").is_size_mismatch());
}

#[test]
fn json_has_code_and_message() {
    assert_eq!(
        ItemError::gone().to_json(),
        json!({"code": "ITEM_GONE", "message": "This item is no longer here."})
    );
}

#[test]
fn changed_is_a_409() {
    let e = ItemError::changed();
    assert_eq!(e.code, ItemCode::Changed);
    assert_eq!(
        (e.code_str(), e.status(), e.message.as_str()),
        ("CHANGED", StatusCode::CONFLICT, "changed while copying")
    );
    let api = e.into_api();
    assert_eq!((api.status, api.code), (StatusCode::CONFLICT, "CHANGED"));
}

#[test]
fn link_unsupported_is_a_409_naming_the_target() {
    let e = ItemError::link_unsupported("/nonexistent/x");
    assert_eq!(e.code, ItemCode::LinkUnsupported);
    assert_eq!(
        (e.code_str(), e.status(), e.message.as_str()),
        (
            "LINK_UNSUPPORTED",
            StatusCode::CONFLICT,
            "link not copied (points to /nonexistent/x)"
        )
    );
}
