//! Finds out whether GitHub itself keeps this account from changing the main branch
//! without a review. Agents use the same account, so nothing else can be relied on.

use serde_json::{Value, json};
use skipper_protocol::{GitHubRepository, MainBranchRule};

use super::gh::{Gh, Problem};

const QUERY: &str = include_str!("main_branch.graphql");

pub async fn main_branch_rule(
    gh: &Gh,
    repository: &GitHubRepository,
) -> Result<MainBranchRule, Problem> {
    let (owner, name) = repository.name.split_once('/').ok_or(Problem::NotFound)?;
    let variables = json!({ "owner": owner, "name": name });
    let data = match gh.graphql(&repository.host, QUERY, variables).await {
        Ok(data) => data,
        Err(problem) => return unknown(problem),
    };
    let branch = &data["repository"]["defaultBranchRef"];
    let Some(name) = branch["name"].as_str() else {
        // Nothing was pushed yet.
        return Ok(MainBranchRule::Unprotected);
    };
    let is_admin = data["repository"]["viewerPermission"] == "ADMIN";
    let mut rules = vec![old_rule(branch, is_admin)];
    rules.extend(new_rules(gh, repository, name).await?);
    // One that cannot be passed is enough, and doubt is better than false safety.
    let order = [
        MainBranchRule::NeedsApproval,
        MainBranchRule::CanBeBypassed,
        MainBranchRule::Unknown,
    ];
    let found = order.into_iter().find(|rule| rules.contains(rule));
    Ok(found.unwrap_or(MainBranchRule::Unprotected))
}

fn unknown(problem: Problem) -> Result<MainBranchRule, Problem> {
    if problem.is_general() {
        return Err(problem);
    }
    Ok(MainBranchRule::Unknown)
}

/// What GitHub calls branch protection. Not everyone may see all of it.
fn old_rule(branch: &Value, is_admin: bool) -> MainBranchRule {
    let needs_review =
        |rule: &Value| rule["requiredApprovingReviewCount"].as_u64().unwrap_or(0) > 0;
    let rule = &branch["branchProtectionRule"];
    if rule.is_null() {
        // Shows that there is a rule, but not who may pass it.
        return if needs_review(&branch["refUpdateRule"]) {
            MainBranchRule::Unknown
        } else {
            MainBranchRule::Unprotected
        };
    }
    if rule["requiresApprovingReviews"] != true || !needs_review(rule) {
        return MainBranchRule::Unprotected;
    }
    let covers_account = rule["isAdminEnforced"] == true || !is_admin;
    let has_exceptions = rule["bypassPullRequestAllowances"]["totalCount"] != 0;
    if covers_account && !has_exceptions {
        MainBranchRule::NeedsApproval
    } else {
        MainBranchRule::CanBeBypassed
    }
}

/// What GitHub calls rulesets.
async fn new_rules(
    gh: &Gh,
    repository: &GitHubRepository,
    branch: &str,
) -> Result<Vec<MainBranchRule>, Problem> {
    let host = &repository.host;
    let path = format!(
        "/repos/{}/rules/branches/{}",
        repository.name,
        encode(branch)
    );
    let rules = match gh.get(host, &path, &[("per_page", "100")], None).await {
        Ok(reply) => reply.map(|reply| reply.body).unwrap_or_default(),
        // A private repository without a paid plan has no such rules.
        Err(Problem::Refused(message)) if message.starts_with("Upgrade to ") => Value::Null,
        Err(problem) => return Ok(vec![unknown(problem)?]),
    };
    let mut found = Vec::new();
    for rule in rules.as_array().into_iter().flatten() {
        let count = &rule["parameters"]["required_approving_review_count"];
        if rule["type"] != "pull_request" || count.as_u64().unwrap_or(0) == 0 {
            continue;
        }
        let Some(id) = rule["ruleset_id"].as_u64() else {
            found.push(MainBranchRule::Unknown);
            continue;
        };
        let path = format!("/repos/{}/rulesets/{id}", repository.name);
        found.push(match gh.get(host, &path, &[], None).await {
            Ok(reply) => match reply.as_ref().map(|it| &it.body["current_user_can_bypass"]) {
                Some(Value::String(bypass)) if bypass == "never" => MainBranchRule::NeedsApproval,
                Some(Value::String(_)) => MainBranchRule::CanBeBypassed,
                _ => MainBranchRule::Unknown,
            },
            Err(problem) => unknown(problem)?,
        });
    }
    Ok(found)
}

/// For a name inside a path.
fn encode(name: &str) -> String {
    name.bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => {
                char::from(byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}
