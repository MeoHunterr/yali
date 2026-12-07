use std::collections::{HashMap, HashSet};

use crate::chat::{ChatMessage, Conversation, ConversationId, MessageId};
use crate::error::CoreError;

/// Positional metadata for navigating sibling branches sharing the same parent message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiblingNav {
    pub index: usize,
    pub total: usize,
    pub prev_id: Option<MessageId>,
    pub next_id: Option<MessageId>,
}

impl Conversation {
    /// Returns true when a pre-tree linear conversation has no parent pointers or active leaf set.
    pub fn is_legacy_linear(&self) -> bool {
        self.active_leaf_id.is_none()
            && self.messages.len() > 1
            && self.messages.iter().all(|m| m.parent_id.is_none())
    }

    /// Upgrades a legacy linear conversation in place with explicit `parent_id` links and `active_leaf_id`.
    pub fn normalize_linear_parents(&mut self) {
        if self.messages.is_empty() {
            self.active_leaf_id = None;
            return;
        }
        if self.is_legacy_linear() || (self.messages.len() == 1 && self.active_leaf_id.is_none()) {
            let mut prev: Option<MessageId> = None;
            for msg in &mut self.messages {
                msg.parent_id = prev;
                prev = Some(msg.id.clone());
            }
            self.active_leaf_id = prev;
        }
    }

    /// Returns the resolved active leaf message ID, falling back to the latest message if unset.
    pub fn active_leaf(&self) -> Option<&MessageId> {
        self.active_leaf_id
            .as_ref()
            .filter(|id| self.messages.iter().any(|m| &m.id == *id))
            .or_else(|| self.messages.last().map(|m| &m.id))
    }

    /// Returns the root-to-target ancestor chain ending at `target_id`.
    pub fn path_to_message(&self, target_id: &MessageId) -> Option<Vec<&ChatMessage>> {
        if self.is_legacy_linear() {
            let pos = self.messages.iter().position(|m| &m.id == target_id)?;
            return Some(self.messages[..=pos].iter().collect());
        }
        let by_id: HashMap<&MessageId, &ChatMessage> =
            self.messages.iter().map(|m| (&m.id, m)).collect();
        let mut cursor = by_id.get(target_id).copied()?;
        let mut chain = Vec::new();
        let mut visited = HashSet::new();
        while visited.insert(&cursor.id) {
            chain.push(cursor);
            let Some(parent_id) = cursor.parent_id.as_ref() else {
                break;
            };
            let Some(parent) = by_id.get(parent_id).copied() else {
                break;
            };
            cursor = parent;
        }
        chain.reverse();
        Some(chain)
    }

    /// Returns the active root-to-leaf message sequence for rendering, inference, and export.
    pub fn active_branch(&self) -> Vec<&ChatMessage> {
        if self.messages.is_empty() {
            return Vec::new();
        }
        if self.is_legacy_linear() {
            return self.messages.iter().collect();
        }
        self.active_leaf()
            .and_then(|leaf_id| self.path_to_message(leaf_id))
            .unwrap_or_default()
    }

    /// Computes `< index+1 / total >` sibling navigation metadata when a node has multiple versions.
    pub fn sibling_nav(&self, msg_id: &MessageId) -> Option<SiblingNav> {
        if self.is_legacy_linear() {
            return None;
        }
        let target = self.messages.iter().find(|m| &m.id == msg_id)?;
        let siblings: Vec<&MessageId> = self
            .messages
            .iter()
            .filter(|m| m.parent_id == target.parent_id)
            .map(|m| &m.id)
            .collect();
        if siblings.len() <= 1 {
            return None;
        }
        let index = siblings.iter().position(|id| *id == msg_id)?;
        let prev_id = index
            .checked_sub(1)
            .and_then(|i| siblings.get(i))
            .cloned()
            .cloned();
        let next_id = siblings.get(index + 1).cloned().cloned();
        Some(SiblingNav {
            index,
            total: siblings.len(),
            prev_id,
            next_id,
        })
    }

    /// Descends from `target_id` to the preferred or most recent leaf in its subtree.
    pub fn deepest_leaf_under(
        &self,
        target_id: &MessageId,
        preferred_children: Option<&HashMap<MessageId, MessageId>>,
    ) -> Option<MessageId> {
        if !self.messages.iter().any(|m| &m.id == target_id) {
            return None;
        }
        let mut cur = target_id.clone();
        let mut visited = HashSet::new();
        visited.insert(cur.clone());
        loop {
            let children: Vec<&MessageId> = self
                .messages
                .iter()
                .filter(|m| m.parent_id.as_ref() == Some(&cur) && !visited.contains(&m.id))
                .map(|m| &m.id)
                .collect();
            if children.is_empty() {
                break;
            }
            let preferred = preferred_children
                .and_then(|map| map.get(&cur))
                .filter(|pref| children.contains(pref));
            let Some(next) = preferred.or_else(|| children.last().copied()) else {
                break;
            };
            cur = next.clone();
            visited.insert(cur.clone());
        }
        Some(cur)
    }

    /// Activates the branch containing `target_id`, restoring its child subtree leaf.
    pub fn select_branch(
        &mut self,
        target_id: &MessageId,
        preferred_children: Option<&HashMap<MessageId, MessageId>>,
    ) -> Option<MessageId> {
        let leaf = self.deepest_leaf_under(target_id, preferred_children)?;
        self.active_leaf_id = Some(leaf.clone());
        Some(leaf)
    }

    /// Clones the active branch path up to and including `up_to_message_id` into a new conversation.
    pub fn fork_up_to(
        &self,
        up_to_message_id: &MessageId,
        new_id: ConversationId,
        new_title: Option<String>,
        now_unix_ms: i64,
    ) -> Result<Self, CoreError> {
        let chain = self
            .path_to_message(up_to_message_id)
            .ok_or_else(|| CoreError::NotFound {
                entity: "message".to_owned(),
                id: up_to_message_id.to_string(),
            })?;
        let mut messages = Vec::with_capacity(chain.len());
        let mut prev_id: Option<MessageId> = None;
        for (idx, src) in chain.into_iter().enumerate() {
            let mut cloned = src.clone();
            let next_id = MessageId::new(format!("{new_id}-m-{}", idx + 1))?;
            cloned.id = next_id.clone();
            cloned.conversation_id = new_id.clone();
            cloned.parent_id = prev_id;
            prev_id = Some(next_id);
            messages.push(cloned);
        }
        let title = new_title
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| {
                let base = if self.title.trim().is_empty() {
                    "Untitled"
                } else {
                    self.title.trim()
                };
                format!("{base} (Fork)")
            });
        let forked = Self {
            id: new_id,
            title,
            model_id: self.model_id.clone(),
            params: self.params.clone(),
            messages,
            active_leaf_id: prev_id,
            created_at_unix_ms: now_unix_ms,
            updated_at_unix_ms: now_unix_ms,
        };
        forked.validate()?;
        Ok(forked)
    }

    /// Truncates messages starting at `from_message_id` (inclusive) or strictly after it.
    pub fn truncate_from(
        &mut self,
        from_message_id: &MessageId,
        inclusive: bool,
    ) -> Result<usize, CoreError> {
        let pos = self
            .messages
            .iter()
            .position(|m| &m.id == from_message_id)
            .ok_or_else(|| CoreError::NotFound {
                entity: "message".to_owned(),
                id: from_message_id.to_string(),
            })?;
        let keep_len = if inclusive { pos } else { pos + 1 };
        let removed = self.messages.len().saturating_sub(keep_len);
        self.messages.truncate(keep_len);
        self.active_leaf_id = self.messages.last().map(|m| m.id.clone());
        Ok(removed)
    }
}
