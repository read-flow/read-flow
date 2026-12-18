//! Source-based mapping between legacy and inline-image Markdown trees.

use cosmic_reader_layout::ContentBlock;
use cosmic_reader_layout::TextOrigin;
use cosmic_reader_layout::TextSpan;
use cosmic_reader_layout::pagination::BlockCut;
use cosmic_reader_layout::pagination::PageAnchor;
use cosmic_reader_layout::pagination::container_child_cut;
use cosmic_reader_layout::pagination::container_child_offset;

pub type ImageOrigins = Vec<(Vec<usize>, usize)>;

fn text_origins(spans: &[TextSpan]) -> Vec<Option<TextOrigin>> {
    spans
        .iter()
        .flat_map(|span| {
            let count = span.text.chars().count();
            if count == span.origins.len() {
                span.origins.iter().cloned().map(Some).collect::<Vec<_>>()
            } else {
                vec![None; count]
            }
        })
        .collect()
}

fn origin_at(
    block: &ContentBlock,
    cut: BlockCut,
    path: &mut Vec<usize>,
    images: &ImageOrigins,
) -> Option<(TextOrigin, bool)> {
    if let Some(children) = cosmic_reader_layout::render::container_children(block) {
        let child = children.get(cut.child)?;
        path.push(cut.child);
        let origin = origin_at(
            child,
            container_child_cut(child, cut.char_offset),
            path,
            images,
        );
        path.pop();
        return origin;
    }
    let spans = match block {
        ContentBlock::Paragraph { spans, .. }
        | ContentBlock::Preformatted { spans, .. }
        | ContentBlock::Heading { spans, .. } => Some(spans.as_slice()),
        ContentBlock::UnorderedList { items } | ContentBlock::OrderedList { items, .. } => {
            Some(items.get(cut.child)?.spans.as_slice())
        }
        _ => None,
    };
    if let Some(spans) = spans {
        let origins = text_origins(spans);
        if let Some(Some(origin)) = origins.get(cut.char_offset) {
            return Some((origin.clone(), false));
        }
        if cut.char_offset == origins.len()
            && let Some(Some(origin)) = origins.last()
        {
            return Some((origin.clone(), true));
        }
    }
    images
        .iter()
        .find(|(image_path, _)| image_path == path)
        .map(|(_, occurrence)| {
            (
                TextOrigin::Image {
                    occurrence: *occurrence,
                },
                false,
            )
        })
}

fn find_origin(
    block: &ContentBlock,
    target: &TextOrigin,
    after: bool,
    path: &mut Vec<usize>,
    images: &ImageOrigins,
) -> Option<BlockCut> {
    if let Some(children) = cosmic_reader_layout::render::container_children(block) {
        for (index, child) in children.iter().enumerate() {
            path.push(index);
            let found = find_origin(child, target, after, path, images);
            path.pop();
            if let Some(cut) = found {
                return Some(BlockCut {
                    child: index,
                    char_offset: container_child_offset(child, cut),
                });
            }
        }
        return None;
    }
    let find_spans = |spans: &[TextSpan], child| {
        text_origins(spans)
            .iter()
            .position(|origin| origin.as_ref() == Some(target))
            .map(|offset| BlockCut {
                child,
                char_offset: offset + usize::from(after),
            })
    };
    let cut = match block {
        ContentBlock::Paragraph { spans, .. }
        | ContentBlock::Preformatted { spans, .. }
        | ContentBlock::Heading { spans, .. } => find_spans(spans, 0),
        ContentBlock::UnorderedList { items } | ContentBlock::OrderedList { items, .. } => items
            .iter()
            .enumerate()
            .find_map(|(index, item)| find_spans(&item.spans, index)),
        _ => None,
    };
    cut.or_else(|| {
        images
            .iter()
            .find(|(image_path, occurrence)| {
                image_path == path
                    && *target
                        == TextOrigin::Image {
                            occurrence: *occurrence,
                        }
            })
            .map(|_| BlockCut::default())
    })
}

/// Maps an anchor only when an exact source identity survives in the new tree.
/// Returns `None` for synthetic or discarded content whose mapping is unknown.
pub fn map_anchor(
    old: &[ContentBlock],
    new: &[ContentBlock],
    old_images: &ImageOrigins,
    new_images: &ImageOrigins,
    anchor: PageAnchor,
) -> Option<PageAnchor> {
    let block = old.get(anchor.block)?;
    let mut path = vec![anchor.block];
    let (origin, after) = origin_at(block, anchor.cut, &mut path, old_images)?;
    for (index, block) in new.iter().enumerate() {
        let mut path = vec![index];
        if let Some(cut) = find_origin(block, &origin, after, &mut path, new_images) {
            return Some(PageAnchor { block: index, cut });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trees(
        html: &str,
    ) -> (
        Vec<ContentBlock>,
        ImageOrigins,
        Vec<ContentBlock>,
        ImageOrigins,
    ) {
        let mut resolve = |_: &str| Some((vec![1], "image/png".to_owned()));
        let (old, old_images) =
            cosmic_reader_layout::content::parse_legacy_markdown_html_with_image_origins(
                html.as_bytes(),
                &mut resolve,
            );
        let (new, new_images) = cosmic_reader_layout::content::parse_markdown_html_with_origins(
            html.as_bytes(),
            &mut resolve,
        );
        (old, old_images, new, new_images)
    }

    #[test]
    fn maps_position_after_inline_image() {
        let (old, old_images, new, new_images) =
            trees("<p>before <img src='x' alt='image'> after</p>");
        let anchor = PageAnchor {
            block: 2,
            cut: BlockCut {
                child: 0,
                char_offset: 2,
            },
        };
        assert_eq!(
            map_anchor(&old, &new, &old_images, &new_images, anchor),
            Some(PageAnchor {
                block: 0,
                cut: BlockCut {
                    child: 0,
                    char_offset: 11
                }
            })
        );
    }

    #[test]
    fn maps_reordered_legacy_list_text_inside_quote() {
        let (old, old_images, new, new_images) = trees(
            "<blockquote><ul><li>before <img src='x' alt='image'> after</li></ul></blockquote>",
        );
        let anchor = PageAnchor {
            block: 0,
            cut: BlockCut {
                child: 0,
                char_offset: 2,
            },
        };
        assert_eq!(
            map_anchor(&old, &new, &old_images, &new_images, anchor),
            Some(PageAnchor {
                block: 0,
                cut: BlockCut {
                    child: 0,
                    char_offset: 11
                }
            })
        );
    }

    #[test]
    fn maps_nested_quote_cut_using_container_encoding() {
        let (old, old_images, new, new_images) = trees(
            "<blockquote><blockquote><p>before <img src='x' alt='image'> after</p></blockquote></blockquote>",
        );
        let ContentBlock::BlockQuote { children } = &old[0] else {
            panic!("{old:?}")
        };
        let inner = BlockCut {
            child: 2,
            char_offset: 2,
        };
        let anchor = PageAnchor {
            block: 0,
            cut: BlockCut {
                child: 0,
                char_offset: container_child_offset(&children[0], inner),
            },
        };
        let ContentBlock::BlockQuote { children } = &new[0] else {
            panic!("{new:?}")
        };
        let expected = PageAnchor {
            block: 0,
            cut: BlockCut {
                child: 0,
                char_offset: container_child_offset(
                    &children[0],
                    BlockCut {
                        child: 0,
                        char_offset: 11,
                    },
                ),
            },
        };
        assert_eq!(
            map_anchor(&old, &new, &old_images, &new_images, anchor),
            Some(expected)
        );
    }

    #[test]
    fn unresolved_duplicate_alt_maps_by_image_occurrence() {
        let html = "<p>same <img src='x' alt='same'> same <img src='x' alt='same'> same</p>";
        let (old, old_images) =
            cosmic_reader_layout::content::parse_legacy_markdown_html_with_image_origins(
                html.as_bytes(),
                &mut |_| None,
            );
        let (new, new_images) = cosmic_reader_layout::content::parse_markdown_html_with_origins(
            html.as_bytes(),
            &mut |_| None,
        );
        let anchor = PageAnchor {
            block: 3,
            cut: BlockCut::default(),
        };
        assert_eq!(
            map_anchor(&old, &new, &old_images, &new_images, anchor),
            Some(PageAnchor {
                block: 0,
                cut: BlockCut {
                    child: 0,
                    char_offset: 12
                }
            })
        );
    }

    #[test]
    fn legacy_image_block_maps_to_inline_object() {
        let (old, old_images, new, new_images) = trees("<p>same <img src='x' alt='same'> same</p>");
        let anchor = PageAnchor {
            block: 1,
            cut: BlockCut::default(),
        };
        assert_eq!(
            map_anchor(&old, &new, &old_images, &new_images, anchor),
            Some(PageAnchor {
                block: 0,
                cut: BlockCut {
                    child: 0,
                    char_offset: 5
                }
            })
        );
    }

    #[test]
    fn footnote_brackets_and_text_retain_distinct_origins() {
        let (old, old_images, new, new_images) =
            trees("<p><a href='#user-content-fn-x'>1</a> <img src='x' alt='image'> after</p>");
        for (old_block, old_offset, new_offset) in [(0, 0, 0), (0, 1, 1), (0, 2, 2), (2, 2, 8)] {
            let anchor = PageAnchor {
                block: old_block,
                cut: BlockCut {
                    child: 0,
                    char_offset: old_offset,
                },
            };
            assert_eq!(
                map_anchor(&old, &new, &old_images, &new_images, anchor),
                Some(PageAnchor {
                    block: 0,
                    cut: BlockCut {
                        child: 0,
                        char_offset: new_offset
                    }
                })
            );
        }
    }

    #[test]
    fn duplicate_text_uses_source_identity() {
        let (old, old_images, new, new_images) =
            trees("<p>same <img src='x' alt='same'> same <img src='x' alt='same'> same</p>");
        let anchor = PageAnchor {
            block: 4,
            cut: BlockCut {
                child: 0,
                char_offset: 1,
            },
        };
        assert_eq!(
            map_anchor(&old, &new, &old_images, &new_images, anchor),
            Some(PageAnchor {
                block: 0,
                cut: BlockCut {
                    child: 0,
                    char_offset: 15
                }
            })
        );
    }
}
