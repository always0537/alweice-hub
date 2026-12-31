use super::*;

#[test]
fn terminals_is_the_newest_feature_and_the_api_stays() {
    assert_eq!(FEATURES.last(), Some(&"terminals"));
    assert_eq!(API_VERSION, 2);
}
