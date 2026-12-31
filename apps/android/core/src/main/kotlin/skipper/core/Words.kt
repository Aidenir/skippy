package skipper.core

import skipper.protocol.*

/** Such as "1 check" and "2 checks". */
fun count(number: Int, one: String, many: String = one + "s") = "$number ${if (number == 1) one else many}"

/** With a capital first letter. */
fun String.asSentence() = replaceFirstChar { it.uppercase() }

// Pull requests

val PullRequest.isOpen get() = details?.let { it.state == PullRequestState.Open } ?: true

/** It can be merged, and the user has not asked for that yet. */
val PullRequest.isReady get() = problem == null && merge !is MergeProgress.Requested &&
    details?.let { it.state == PullRequestState.Open && it.blockers.isEmpty() } == true

val PullRequest.name get() = details?.title ?: "Pull request #$number"

/** What the user or an agent has to act on comes before what only takes time. */
private val pressing = listOf(
    MergeBlocker.ChecksFailed, MergeBlocker.Conflicts, MergeBlocker.ChangesRequested,
    MergeBlocker.OpenComments, MergeBlocker.ChecksRunning, MergeBlocker.ChecksNotStarted,
    MergeBlocker.ReviewNeeded, MergeBlocker.BehindTarget, MergeBlocker.Draft, MergeBlocker.FromOutside,
    MergeBlocker.OtherRule, MergeBlocker.Unknown)

/** Everything that keeps it from being merged, the most pressing first. */
val PullRequest.reasonsToWait: List<String> get() = details?.takeIf { it.state == PullRequestState.Open }
    ?.let { details -> details.blockers.sortedBy(pressing::indexOf).map(details::words) }.orEmpty()

/** Where it stands, such as "ready to merge" or "2 checks failed". */
val PullRequest.summary: String get() {
    if (problem != null) return "cannot be read"
    return when (details?.state) {
        null -> "just opened"
        PullRequestState.Merged -> "merged"
        PullRequestState.Closed -> "closed"
        PullRequestState.Open ->
            if (merge is MergeProgress.Requested) "merging" else reasonsToWait.firstOrNull() ?: "ready to merge"
    }
}

private fun PullRequestDetails.words(blocker: MergeBlocker): String = when (blocker) {
    MergeBlocker.ChecksFailed ->
        "${count(checks.count { it.status == CheckStatus.Failed }, "check")} failed"
    MergeBlocker.Conflicts -> "has conflicts"
    MergeBlocker.ChangesRequested -> "changes requested"
    MergeBlocker.OpenComments -> count(openComments.size, "open comment")
    MergeBlocker.ChecksRunning -> "checks running"
    MergeBlocker.ChecksNotStarted -> "checks have not started"
    MergeBlocker.ReviewNeeded -> "needs a review"
    MergeBlocker.BehindTarget -> "behind $targetBranch"
    MergeBlocker.Draft -> "draft"
    MergeBlocker.FromOutside -> "from someone outside"
    MergeBlocker.OtherRule -> "a rule on GitHub blocks it"
    MergeBlocker.Unknown -> "GitHub is checking it"
}

/** Such as "11 of 12 checks passed". Null without checks. */
val PullRequestDetails.checksSummary: String? get() = checks.takeIf { it.isNotEmpty() }
    ?.let { all -> "${all.count { it.status == CheckStatus.Passed }} of ${count(all.size, "check")} passed" }

/** Such as "Fixing 1 failed check, attempt 2 of 3". */
val AutomaticFix.summary: String get() {
    val checks = problems.count { it is FixProblem.Check }
    val authors = problems.mapNotNull { (it as? FixProblem.Comment)?.data?.author }
    val what = listOfNotNull(
        if (checks > 0) count(checks, "failed check") else null,
        // More names than one make the line too long.
        if (authors.isEmpty()) null
        else count(authors.size, "comment") + (authors.distinct().singleOrNull()?.let { " by $it" } ?: ""),
        if (problems.any { it is FixProblem.Conflicts }) "conflicts" else null,
    ).joinToString(", ").ifEmpty { "its problems" }
    return when (state) {
        FixState.Waiting -> "Will be fixed: $what"
        FixState.Working -> "Fixing $what, attempt $attempt of $maxAttempts"
        FixState.Checking -> "Fixed $what, waits for GitHub"
        FixState.NeedsYou -> "Asks you about $what"
        FixState.Stopped -> "Left as it is: $what"
    }
}

// Tasks

/** Where a task stands for the user, in the order that matters most to them. */
enum class TaskStage(val title: String) {
    NeedsYou("Needs you"), Working("Working"), Waiting("Waiting"), NotStarted("Not started"), Done("Done")
}

/**
 * A task only needs the user when it cannot go on without them. One that waits for checks or for a
 * merge that was already asked for does not.
 */
fun Overview.stage(task: ProjectTask): TaskStage = when (task.status) {
    TaskStatus.NeedsYou -> TaskStage.NeedsYou
    TaskStatus.ReadyToMerge ->
        if (pullRequests(task.id).any { it.isReady } || subtasks(task.id).isNotEmpty()) TaskStage.NeedsYou
        else TaskStage.Waiting
    TaskStatus.Working -> TaskStage.Working
    TaskStatus.InReview, TaskStatus.Paused -> TaskStage.Waiting
    TaskStatus.NotStarted -> TaskStage.NotStarted
    TaskStatus.Done, TaskStatus.Canceled -> TaskStage.Done
}

/** One line on what a task does or waits for. Null when its group already says it. */
fun Overview.activity(task: ProjectTask): String? {
    val progress = task.progress?.ifEmpty { null }?.asSentence()
    return when (task.status) {
        TaskStatus.NeedsYou -> question(task) ?: "Its agent could not go on"
        TaskStatus.ReadyToMerge -> if (stage(task) == TaskStage.NeedsYou) "Ready to merge" else "Merging"
        TaskStatus.Working -> progress
        TaskStatus.InReview -> {
            // The one that is furthest from being merged holds up the task.
            val slowest = pullRequests(task.id).firstOrNull { it.isOpen && !it.isReady }
            slowest?.fix?.summary ?: slowest?.summary?.asSentence() ?: progress
        }
        TaskStatus.Paused -> progress?.let { "Paused. Last: $it" } ?: "Paused"
        TaskStatus.Canceled -> "Canceled"
        TaskStatus.NotStarted, TaskStatus.Done -> null
    }
}

private fun Overview.question(task: ProjectTask): String? {
    val asked = chats(task.id).flatMap { requests(it.id) }.firstOrNull()
    return when (val content = asked?.content) {
        is RequestContent.Permission -> "Asks: ${content.data.title}"
        is RequestContent.Questions -> content.data.questions.firstOrNull()?.text
        is RequestContent.Plan -> "Has a plan for you to read"
        null -> if (subtasks(task.id).any { it.status == TaskStatus.NeedsYou }) "A subtask needs you" else null
    }
}

// Lasting answers

/** Such as "Merge ready pull requests without asking". */
val StandingAnswer.summary: String get() {
    val deed = when (action) {
        AskedFirst.Merge -> "Merge ready pull requests"
        AskedFirst.PushToMainBranch -> "Push to the main branch"
        AskedFirst.ChangeBranchRules -> "Change the rules that protect a branch"
        AskedFirst.RelatedTickets -> "Start related tickets"
        AskedFirst.WiderScope -> "Widen the trip, such as with another repository"
        AskedFirst.MoreFixAttempts -> "Go on after the usual number of failed fixes"
        AskedFirst.ReplyToReviewers -> "Reply to reviewers"
        AskedFirst.PaidUsage -> "Work past the plan’s limit, which can cost extra"
    }
    return if (allowed) "$deed without asking" else "Ask before: ${deed.replaceFirstChar { it.lowercase() }}"
}

/** Such as "in “Gift cards”". Null when the place is gone. */
fun Overview.name(place: AnswerPlace): String? = when (place) {
    is AnswerPlace.Chat -> chats[place.data]?.let { "in “${name(it)}”" }
    is AnswerPlace.Task -> tasks[place.data]?.let { "for “${it.title}”" }
    is AnswerPlace.Project -> projects[place.data]?.let { "in “${it.name}”" }
    is AnswerPlace.Server -> "everywhere on this server"
}

// Services

val ServiceState.summary: String get() = when (this) {
    ServiceState.Unknown -> "Not checked yet"
    ServiceState.Connected -> "Connected"
    ServiceState.NotInstalled -> "Not installed on the server"
    ServiceState.SignedOut -> "Not connected"
    ServiceState.SignInRejected -> "The sign-in no longer works"
    is ServiceState.LimitReached -> "Too many requests. Goes on later"
    ServiceState.Unreachable -> "Does not answer. The server keeps trying"
}

/** What the user chose, in the words of the question. */
fun words(request: Request, answer: Answer): String = when (answer) {
    is Answer.Permission -> (request.content as? RequestContent.Permission)?.data?.options
        ?.firstOrNull { it.id == answer.data.optionId }?.label ?: "Answered"
    is Answer.Plan -> if (answer.data.approved) "Plan approved" else "Plan not approved"
    is Answer.Questions -> {
        val options = (request.content as? RequestContent.Questions)?.data?.questions.orEmpty().flatMap { it.options }
        answer.data.answers.flatMap { given ->
            given.optionIds.mapNotNull { id -> options.firstOrNull { it.id == id }?.label } + listOfNotNull(given.text)
        }.joinToString(", ").ifEmpty { "Answered" }
    }
}

// Time and limits

/** Such as "2d 1h", "1h 24m" or "5m". */
fun shortDuration(millis: Long): String {
    val minutes = millis.coerceAtLeast(0) / 60_000
    val (days, hours) = minutes / 1440 to minutes / 60 % 24
    return when {
        days > 0 -> "${days}d ${hours}h"
        hours > 0 -> "${hours}h ${minutes % 60}m"
        else -> "${minutes}m"
    }
}

/** How much of the period has passed, from 0 to 1. */
fun PlanLimit.elapsed(now: Long): Float? {
    val resetsAt = resetsAt ?: return null
    val period = periodMinutes?.toLong()?.takeIf { it > 0 } ?: return null
    return (1 - (resetsAt.toLong() - now) / (period * 60_000f)).coerceIn(0f, 1f)
}

/** Limits for one model alone are left out, because the meter has no room to explain them. */
fun PlanLimits.limit(kind: PlanLimitKind) = limits.firstOrNull { it.kind == kind && it.scope == null }

/** Whether someone typed the address of a repository to copy, and not a folder on the server. */
fun isRepositoryAddress(text: String): Boolean {
    val clean = text.trim()
    if (clean.any { it.isWhitespace() }) return false
    listOf("https://", "ssh://", "git@").firstOrNull(clean::startsWith)?.let { return clean.length > it.length }
    val parts = clean.split('/')
    return parts.size == 2 && parts.all { part ->
        part.isNotEmpty() && part != "." && part != ".." &&
            part.all { it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' || it in "-_." }
    }
}
