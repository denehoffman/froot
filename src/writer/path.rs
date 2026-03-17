use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use crate::rootio::streamer::StreamerRegistry;
use crate::tree::PrimitiveKind;
use crate::{Error, ErrorContext, Result, UnsupportedKind};

use super::pending::{PendingContent, PendingDirectory};

pub(super) fn parse_directory_path<'a>(path: &'a str, file_path: &Path) -> Result<Vec<&'a str>> {
    let (directories, leaf) = parse_write_path(path, file_path)?;
    let mut all = directories;
    all.push(leaf);
    Ok(all)
}

pub(super) fn ensure_pending_directory_path(
    content: &mut PendingContent,
    directories: &[&str],
    user_streamers: &Rc<RefCell<StreamerRegistry>>,
    file_path: &Path,
) -> Result<Vec<usize>> {
    let mut indices = Vec::with_capacity(directories.len());
    let mut current = content;

    for name in directories {
        if name.is_empty() || name.contains('/') {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "directory names must be non-empty single path segments",
                },
                context: Box::new(file_context(file_path)),
            });
        }

        let index = if let Some(index) = current
            .directories
            .iter()
            .position(|directory| directory.name == *name)
        {
            index
        } else {
            current.directories.push(PendingDirectory {
                name: (*name).to_owned(),
                title: (*name).to_owned(),
                content: PendingContent {
                    tree: None,
                    objects: Vec::new(),
                    directories: Vec::new(),
                },
                user_streamers: Rc::clone(user_streamers),
            });
            current.directories.len() - 1
        };
        indices.push(index);
        current = &mut current.directories[index].content;
    }

    Ok(indices)
}

pub(super) fn parse_write_path<'a>(
    path: &'a str,
    file_path: &Path,
) -> Result<(Vec<&'a str>, &'a str)> {
    let trimmed = path.trim_matches('/');
    if trimmed.is_empty() {
        return Err(Error::MissingPath {
            path: path.to_owned(),
            context: Box::new(file_context(file_path)),
        });
    }

    let segments: Vec<_> = trimmed.split('/').collect();
    if segments.iter().any(|segment| segment.is_empty()) {
        return Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "write paths must not contain empty segments",
            },
            context: Box::new(file_context(file_path).with_object_path(path.to_owned())),
        });
    }

    let (leaf, directories) = segments
        .split_last()
        .expect("non-empty write path should always have a leaf segment");
    Ok((directories.to_vec(), *leaf))
}

pub(super) fn ensure_pending_content_path<'a>(
    content: &'a mut PendingContent,
    directories: &[&str],
    user_streamers: &Rc<RefCell<StreamerRegistry>>,
    file_path: &Path,
) -> Result<&'a mut PendingContent> {
    let indices = ensure_pending_directory_path(content, directories, user_streamers, file_path)?;
    let mut current = content;
    for index in indices {
        current = &mut current.directories[index].content;
    }
    Ok(current)
}

pub(super) fn file_context(path: &Path) -> ErrorContext {
    ErrorContext::default().with_file_path(path.to_path_buf())
}

pub(super) fn tree_context(path: &Path, tree_name: &str) -> ErrorContext {
    ErrorContext::default()
        .with_file_path(path.to_path_buf())
        .with_object_path(tree_name.to_owned())
}

pub(super) fn branch_context(path: &Path, tree_name: &str, branch_name: &str) -> ErrorContext {
    tree_context(path, tree_name).with_branch_path(format!("{tree_name}/{branch_name}"))
}

pub(super) fn branch_title(name: &str, primitive: PrimitiveKind, len: usize) -> String {
    if len == 1 {
        format!("{name}/{}", leaflist_code(primitive))
    } else {
        format!("{name}[{len}]/{}", leaflist_code(primitive))
    }
}

pub(super) fn leaflist_code(kind: PrimitiveKind) -> char {
    match kind {
        PrimitiveKind::Int8 => 'B',
        PrimitiveKind::UInt8 => 'b',
        PrimitiveKind::Int16 => 'S',
        PrimitiveKind::UInt16 => 's',
        PrimitiveKind::Int32 => 'I',
        PrimitiveKind::UInt32 => 'i',
        PrimitiveKind::Int64 => 'L',
        PrimitiveKind::UInt64 => 'l',
        PrimitiveKind::Bool => 'O',
        PrimitiveKind::Float32 => 'F',
        PrimitiveKind::Float64 => 'D',
    }
}
