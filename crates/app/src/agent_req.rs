//! Read/unread marks for the user's agent (opening mail evidence reads it),
//! over dd-link's [`crate::agent`] API (persistent outbox, batched marks).
//! Tests never touch the store or the real config: requests are only recorded.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Req {
    MarkRead(Vec<String>),
    MarkUnread(Vec<String>),
}

#[cfg(test)]
static SENT: std::sync::Mutex<Vec<(String, Req)>> = std::sync::Mutex::new(Vec::new());

/// Queue a request for the user's agent. `Ok(request_id)` (empty for marks,
/// which are coalesced and batched by the outbox).
#[cfg(not(test))]
pub fn request(r: Req) -> Result<String, String> {
    use crate::agent;
    match r {
        Req::MarkRead(ids) => agent::mark(&ids, true).map(|()| String::new()),
        Req::MarkUnread(ids) => agent::mark(&ids, false).map(|()| String::new()),
    }
    .map_err(|e| e.to_string())
}

#[cfg(test)]
pub fn request(r: Req) -> Result<String, String> {
    let id = daily_agentlink::webhook::new_request_id().map_err(|e| e.to_string())?;
    if let Ok(mut v) = SENT.lock() {
        v.push((id.clone(), r));
    }
    Ok(id)
}

/// Requests made so far (newest last).
#[cfg(test)]
pub fn sent() -> Vec<(String, Req)> {
    SENT.lock().map(|v| v.clone()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_get_uuid_v4_ids_and_are_recorded() {
        let a = request(Req::MarkRead(vec!["m1".into()])).unwrap();
        let b = request(Req::MarkRead(vec!["m1".into()])).unwrap();
        assert_ne!(a, b);
        assert_eq!(a.len(), 36);
        assert_eq!(&a[14..15], "4");
        assert!(sent().iter().any(|(id, _)| *id == a));
    }
}
