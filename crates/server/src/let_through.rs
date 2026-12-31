//! Answers what an agent has to ask about, where the user has allowed it for good.

use anyhow::Result;
use skipper_protocol::{
    Answer, AnswerPlace, AskedFirst, Chat, LastingChoice, PermissionAnswer, PermissionKind,
    PermissionOption, RequestContent,
};

use crate::agent_events::Session;
use crate::asks_first::{Act, ActKind};
use crate::driver::{AgentEvent, Driver};
use crate::store::Tx;

const ALLOW_FROM_NOW_ON: &str = "allow-from-now-on";

/// An allowed merge is Skipper's own to make, once nothing blocks it.
const SKIPPER_MERGES: &str = "merging is allowed, but Skipper does it by itself, as soon as \
    nothing blocks the pull request and you have ended your turn. So end your turn instead of \
    waiting for it. The user merges what does not come from a worktree of this task. Run anything else in this command separately.";

fn action(act: &Act) -> AskedFirst {
    match act.kind {
        ActKind::Merge => AskedFirst::Merge,
        ActKind::PushToDefaultBranch => AskedFirst::PushToMainBranch,
        ActKind::ChangeBranchRules => AskedFirst::ChangeBranchRules,
    }
}

impl Tx<'_> {
    /// Replaces questions that the user need not see with their answers.
    pub fn let_through(
        &self,
        session: &Session,
        driver: &dyn Driver,
        mut events: Vec<AgentEvent>,
    ) -> Result<Vec<AgentEvent>> {
        for event in &mut events {
            let AgentEvent::Asked {
                key, content, acts, ..
            } = event
            else {
                continue;
            };
            let Some(chat) = self.chat(&session.chat_id)? else {
                continue;
            };
            let RequestContent::Permission(permission) = &mut *content else {
                continue;
            };
            let Some(actions) = self.can_be_allowed(acts, &chat)? else {
                continue;
            };
            let merges = actions.contains(&AskedFirst::Merge);
            let mut needs_yes = Vec::new();
            for action in actions {
                if !self.is_allowed(action, &chat.id)? && !needs_yes.contains(&action) {
                    needs_yes.push(action);
                }
            }
            // Skipper only merges by itself what belongs to a task.
            if merges && needs_yes.is_empty() && chat.task_id.is_none() {
                continue;
            }
            let (kind, note) = match merges && needs_yes.is_empty() {
                true => (PermissionKind::RejectOnce, Some(SKIPPER_MERGES.to_owned())),
                false => (PermissionKind::AllowOnce, None),
            };
            let mut options = permission.options.iter();
            let once = options.find(|option| option.kind == kind);
            match (needs_yes.as_slice(), once, &chat.project_id) {
                ([], Some(once), _) => {
                    let answer = Answer::Permission(PermissionAnswer {
                        option_id: once.id.clone(),
                        note,
                    });
                    let input = driver.answer(&session.driver_state, key, content, &answer);
                    *event = AgentEvent::Send { input };
                }
                ([action], Some(_), Some(project)) => permission.options.push(PermissionOption {
                    id: ALLOW_FROM_NOW_ON.into(),
                    label: "Allow from now on in this project".into(),
                    kind: PermissionKind::AllowAlways,
                    lasting: Some(LastingChoice {
                        action: *action,
                        place: AnswerPlace::Project(project.clone()),
                    }),
                }),
                _ => {}
            }
        }
        Ok(events)
    }

    /// What the user would have to allow for all of this. Nothing if they have to look at it
    /// each time: when it is unclear, or outside the project's own repositories.
    fn can_be_allowed(&self, acts: &[Act], chat: &Chat) -> Result<Option<Vec<AskedFirst>>> {
        let project = match &chat.project_id {
            Some(id) => self.project(id)?,
            None => None,
        };
        // Without any, it is a real question.
        let Some(project) = project.filter(|_| !acts.is_empty()) else {
            return Ok(None);
        };
        let own: Vec<String> = self
            .project_repositories(&project)?
            .into_iter()
            .filter_map(|repository| repository.github)
            .filter(|github| github.host == "github.com")
            .map(|github| github.name.to_lowercase())
            .collect();
        let is_own = |act: &Act| {
            let name = act.repository.as_ref().map(|name| name.to_lowercase());
            name.is_some_and(|name| own.contains(&name))
        };
        if !acts.iter().all(|act| !act.always_asks && is_own(act)) {
            return Ok(None);
        }
        Ok(Some(acts.iter().map(action).collect()))
    }
}
