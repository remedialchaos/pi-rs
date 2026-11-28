//! Helper for checking granted member/flag sets on a held reference or `ObjectSelf`.

use pi_rs_chord::data::ChordError;

/// Runs `f` if `member` is present in `granted`, otherwise returns a `forbidden` Chord error.
pub fn with_granted<T, F>(granted: &[String], member: &str, f: F) -> Result<T, Box<ChordError>>
where
    F: FnOnce() -> Result<T, Box<ChordError>>,
{
    if granted.iter().any(|g| g == member) {
        f()
    } else {
        Err(Box::new(ChordError::new(
            "forbidden",
            format!("not granted: {member}"),
        )))
    }
}
