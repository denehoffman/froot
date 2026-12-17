//! TTree branches, projections, skims and tree-owned UserInfo.
//!
//! Start with [`TTree::rows`], [`TTree::branch`] or [`TTree::batches`].
//! Use [`create_tree`](crate::PathWriter::create_tree) with the source schema
//! to keep all supported branches, or select fields first with [`TTree::select`].

pub use crate::encoder::TreeObject;
pub use crate::objects::UserInfoProperties;
pub use crate::ttree::lazy::{LazyRow, LazyRows, TreeRow, TreeValue, TreeView};
pub use crate::ttree::{
    BatchReader, Batches, BranchInfo, ObjectAvailability, PreparedProjection, PreparedRead,
    ProjectionBatches, ProjectionReader, ReadBranch, ReadExplanation, SelectedTreeBatch, TTree,
    TreeBatch, TreeBatches, TreeBranch, TreeSelection, UnavailableUserObject, UserInfo,
    UserInfoEntry, UserInfoStringElement, UserInfoStringList, UserInfoStringListMap,
    UserInfoStringListPair, UserInfoStringMap, UserInfoStringPair, UserInfoValue,
};
pub use crate::writer::{
    CountedBranch, CountedTreeWriter, CountedValues, FixedLeaf, LeafValues, NamedLeaf,
    TreeBranchTarget, TreeBranchValues, TreeSkim, TreeWriteTarget, UserInfoBuilder, UserInfoTarget,
};
