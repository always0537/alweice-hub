use super::*;

fn refused(status: Option<u16>) -> CallError {
    let said = "No.".to_string();
    CallError::Refused { status, said }
}

#[test]
fn reading_and_changing_fail_differently() {
    let no = || HostError::Refused("No.".to_string());
    let unclear = || HostError::Unreachable(UNCLEAR.to_string());
    for (error, reading, changing) in [
        (CallError::Unknown, unclear(), HostError::Unknown),
        (refused(Some(408)), no(), HostError::Unknown),
        (refused(Some(500)), no(), HostError::Unknown),
        (refused(Some(599)), no(), HostError::Unknown),
        (refused(Some(403)), no(), no()),
        (refused(None), no(), no()),
        (refused(Some(429)), HostError::TooMany, HostError::TooMany),
    ] {
        assert_eq!(HostError::of_reading(error.clone()), reading, "{error:?}");
        assert_eq!(HostError::of_changing(error.clone()), changing, "{error:?}");
    }
    for error in [
        CallError::NotConnected,
        CallError::Unreachable("The connection failed.".to_string()),
    ] {
        let reading = HostError::of_reading(error.clone());
        assert!(matches!(reading, HostError::Unreachable(_)), "{error:?}");
        assert_eq!(HostError::of_changing(error), reading);
    }
}
