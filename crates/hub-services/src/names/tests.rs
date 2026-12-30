use super::*;
use crate::service::bitbucket;

const BITBUCKET_TOOLS: [&str; 52] = [
    "addBitbucketRepoPullRequestComment",
    "approveBitbucketRepoPullRequest",
    "atlassianUserInfo",
    "createBitbucketRepoBranch",
    "createBitbucketRepoCommit",
    "createBitbucketRepoPullRequest",
    "createBitbucketRepoPullRequestTask",
    "declineBitbucketRepoPullRequest",
    "getAccessibleAtlassianResources",
    "getBitbucketRepoBranch",
    "getBitbucketRepoCommit",
    "getBitbucketRepoCommitReport",
    "getBitbucketRepoCommitReportAnnotations",
    "getBitbucketRepoDefaultReviewers",
    "getBitbucketRepoDeployment",
    "getBitbucketRepoEnvironment",
    "getBitbucketRepoFileContent",
    "getBitbucketRepoPipeline",
    "getBitbucketRepoPipelineStep",
    "getBitbucketRepoPipelineStepLog",
    "getBitbucketRepoPipelineStepTestReport",
    "getBitbucketRepoPullRequest",
    "getBitbucketRepoPullRequestDiff",
    "getBitbucketRepoPullRequestMergeability",
    "getBitbucketRepository",
    "getBitbucketWorkspace",
    "getContentFormatGuide",
    "listBitbucketRepoCommitPullRequests",
    "listBitbucketRepoCommitReports",
    "listBitbucketRepoCommits",
    "listBitbucketRepoDeployments",
    "listBitbucketRepoEnvironments",
    "listBitbucketRepoPipelineStepTestCases",
    "listBitbucketRepoPipelineSteps",
    "listBitbucketRepoPipelines",
    "listBitbucketRepoPullRequestComments",
    "listBitbucketRepoPullRequestTasks",
    "listBitbucketRepoPullRequests",
    "listBitbucketRepositories",
    "listBitbucketWorkspaceProjects",
    "listBitbucketWorkspacePullRequests",
    "listBitbucketWorkspaces",
    "listMyBitbucketPullRequests",
    "listMyBitbucketReviewRequests",
    "mergeBitbucketRepoPullRequest",
    "reopenBitbucketRepoPullRequestComment",
    "requestChangesOnBitbucketRepoPullRequest",
    "resolveBitbucketRepoPullRequestComment",
    "runBitbucketRepoPipeline",
    "setBitbucketRepoPullRequestTaskState",
    "updateBitbucketRepoPullRequest",
    "updateBitbucketRepoPullRequestComment",
];

#[test]
fn every_bitbucket_tool_can_be_used() {
    let list = BITBUCKET_TOOLS.map(|name| json!({ "name": name }));
    let bitbucket = bitbucket();

    let short = named(bitbucket.agent_prefix(), &list);
    let names: Vec<_> = short.iter().map(|tool| tool.name.clone()).collect();
    assert_eq!(names, BITBUCKET_TOOLS.map(|name| format!("bb_{name}")));
    assert!(short.iter().all(|tool| tool.unusable.is_none()));

    let long = named(&bitbucket.id, &list);
    let is_bad = |tool: &Tool| tool.unusable == Some(Unusable::BadName);
    assert!(long.iter().any(is_bad));
}
