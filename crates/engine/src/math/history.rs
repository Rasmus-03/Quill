use crate::Session;

pub(crate) const MATH_HISTORY_CAP: usize = 50;

pub(crate) fn push_math_history(s: &mut Session, answer: &str) {
    if s.math_history.first().map(String::as_str) == Some(answer) {
        return;
    }
    s.math_history.insert(0, answer.to_string());
    s.math_history.truncate(MATH_HISTORY_CAP);
    if crate::math::persist::sync_math_state(s) {
        s.touch();
    }
}
