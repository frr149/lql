//! Contract tests: the two Linear behaviours `FakeLinear` assumes about
//! positions, checked against the real API (PRD T00b).
//!
//! `#[ignore]`d: they need the network and they WRITE. Run them only against a
//! throw-away project, never a real epic:
//!
//!     LINEAR_API_KEY=… LQL_CONTRACT_TEAM_ID=<team uuid> \
//!     LQL_CONTRACT_PROJECT_ID=<test project uuid> \
//!     cargo test --test contract_tests -- --ignored
//!
//! Each run leaves two issues titled "lql contract test" in that project.
//! If Linear changes, these fail and the fake is corrected, not the tests.

use lql::client::{Client, GraphQLClient};
use lql::config::AuthConfig;
use lql::domain::ids::{ProjectId, ProjectRef};
use lql::order::{Target, create_at, read_order};

fn env(name: &str) -> String {
    std::env::var(name)
        .unwrap_or_else(|_| panic!("set {name} (a throw-away project, never a real epic)"))
}

#[test]
#[ignore]
fn contract_linear_sort_order_on_create() {
    let client = Client::new(&AuthConfig::default()).expect("LINEAR_API_KEY");
    let team = env("LQL_CONTRACT_TEAM_ID");
    let project = ProjectRef {
        id: ProjectId::from_linear(env("LQL_CONTRACT_PROJECT_ID")),
        name: "contract".into(),
    };
    let before = read_order(&client, &project).expect("read order");

    // 1. A plain create (no sortOrder) goes to the top: below the minimum.
    let data = client
        .query(
            lql::queries::CREATE_MUTATION,
            serde_json::json!({"input": {"title": "lql contract test", "teamId": team, "projectId": project.id.as_str()}}),
        )
        .expect("create");
    let so = data["issueCreate"]["issue"]["sortOrder"]
        .as_f64()
        .expect("sortOrder");
    if let Some(min) = before.issues().first() {
        assert!(
            so < min.sort_order.get(),
            "FakeLinear assumes new issues go to the top"
        );
    }

    // 2. create_at(Last) ends last, confirmed by re-reading.
    let input = serde_json::json!({"title": "lql contract test", "teamId": team, "projectId": project.id.as_str()});
    let (_, report) = create_at(&client, &project, input, &Target::Last).expect("create_at");
    assert_eq!(report.slot().rank().get(), report.slot().of(), "last");
}
