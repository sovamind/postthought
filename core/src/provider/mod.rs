pub mod gmail;
pub mod graph;

use crate::model::{Change, Folder, Message};
use anyhow::Result;

#[allow(async_fn_in_trait)]
pub trait Mailbox {
    async fn folders(&mut self) -> Result<Vec<Folder>>;
    /// Ids in `folder`, in pages, then their details. `each` returns false to stop.
    async fn scan(&mut self, folder: &Folder, each: &mut dyn FnMut(Vec<Result<Message>>) -> bool) -> Result<()>;
    /// Makes sure the folder or label exists.
    async fn ensure(&mut self, path: &[String]) -> Result<()>;
    /// One result per change, in the same order.
    async fn apply(&mut self, changes: &[Change]) -> Vec<Result<()>>;
}
