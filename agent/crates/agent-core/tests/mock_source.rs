use agent_core::pb::{Category, Engine};
use agent_core::{MockSource, Source};

#[tokio::test]
async fn mock_source_is_deterministic_and_finite() {
    let mut a = MockSource::new("inst-1", 7, Some(10));
    let mut b = MockSource::new("inst-1", 7, Some(10));

    let mut seen = Vec::new();
    while let Some(batch) = a.next_batch().await.unwrap() {
        assert!(batch.len() <= 7);
        assert!(!batch.is_empty());
        seen.extend(batch);
    }
    let mut again = Vec::new();
    while let Some(batch) = b.next_batch().await.unwrap() {
        again.extend(batch);
    }

    assert_eq!(seen.len(), 10);
    assert_eq!(seen, again);
    let seqs: Vec<u64> = seen.iter().map(|e| e.sequence_no).collect();
    assert_eq!(seqs, (1..=10).collect::<Vec<_>>());
    assert!(seen.iter().all(|e| e.instance_id == "inst-1"));
    assert!(seen.iter().all(|e| e.engine == Engine::SqlServer as i32));
    assert!(seen.iter().all(|e| e.received_at.is_none()));
    assert!(seen.iter().any(|e| e.category == Category::Login as i32));
    assert!(seen.iter().any(|e| e.category == Category::Ddl as i32));
    // Exhausted sources stay exhausted.
    assert!(a.next_batch().await.unwrap().is_none());
}
