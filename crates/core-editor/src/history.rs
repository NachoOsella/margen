use crate::change::Transaction;

/// Window in which consecutive typing becomes one undo step.
pub const TYPING_GROUP_MS: u64 = 500;

/// Number of undo steps kept before the oldest are dropped.
const HISTORY_LIMIT: usize = 200;

/// What a transaction is, for undo grouping. Moving the caret or running a command breaks a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditKind {
    TypingInsert,
    TypingDelete,
    Other,
}

struct Group {
    transactions: Vec<Transaction>,
}

/// Undo and redo stacks of transaction groups.
pub(crate) struct History {
    undo: Vec<Group>,
    redo: Vec<Group>,
    limit: usize,
    typing: Option<(EditKind, u64)>,
}

impl Default for History {
    fn default() -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            limit: HISTORY_LIMIT,
            typing: None,
        }
    }
}

impl History {
    /// Records a transaction, coalescing it into the previous group when it continues the same
    /// typing run within [`TYPING_GROUP_MS`] and starts where the previous transaction left off.
    pub fn record(&mut self, transaction: Transaction, kind: EditKind, now_ms: u64) {
        let elapsed = self
            .typing
            .map(|(last_kind, at)| {
                last_kind == kind && now_ms.saturating_sub(at) <= TYPING_GROUP_MS
            })
            .unwrap_or(false);
        let continues = self
            .undo
            .last()
            .and_then(|group| group.transactions.last())
            .is_some_and(|last| last.after == transaction.before);
        let groups = matches!(kind, EditKind::TypingInsert | EditKind::TypingDelete);

        if groups && elapsed && continues {
            self.undo
                .last_mut()
                .expect("a continuing edit has a group")
                .transactions
                .push(transaction);
        } else {
            self.undo.push(Group {
                transactions: vec![transaction],
            });
            if self.undo.len() > self.limit {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.typing = groups.then_some((kind, now_ms));
    }

    /// Ends the current typing run, for example when the view moves the caret.
    pub fn break_group(&mut self) {
        self.typing = None;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Moves the newest group to the redo stack and returns it, newest transaction last.
    pub fn undo(&mut self) -> Option<Vec<Transaction>> {
        let group = self.undo.pop()?;
        self.typing = None;
        let transactions = group.transactions;
        self.redo.push(Group {
            transactions: transactions.clone(),
        });
        Some(transactions)
    }

    /// Moves the newest undone group back to the undo stack and returns it.
    pub fn redo(&mut self) -> Option<Vec<Transaction>> {
        let group = self.redo.pop()?;
        self.typing = None;
        let transactions = group.transactions;
        self.undo.push(Group {
            transactions: transactions.clone(),
        });
        Some(transactions)
    }
}
