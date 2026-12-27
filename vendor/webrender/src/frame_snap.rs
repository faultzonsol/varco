/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Frame-time pass that snaps cluster and clip-tree rects to the device
//! pixel grid. Runs once near the start of frame building, after
//! `spatial_tree.update_tree`, and writes the `snapped_*` rect fields that
//! downstream visibility / prepare / batch consumers read.
//!
//! local patch: upstream snaps every prim here too. Those of a long page are
//! many and most of them are out of view, so the visibility pass snaps those
//! that it looks at, with a [`PrimSnapper`].

use api::units::{LayoutRect, RasterPixelScale};
use crate::clip::ClipTree;
use crate::picture::PrimitiveCluster;
use crate::prim_store::{PrimitiveInstance, PrimitiveStore};
use crate::space::SpaceSnapper;
use crate::spatial_tree::{SpatialNodeIndex, SpatialTree};
use crate::util::MaxRect;
use crate::visibility::PrimitiveDrawHeader;

/// Snap the per-frame rect state that depends on the current spatial tree:
/// each cluster's `snapped_bounding_rect` and each clip-tree node's rect. All
/// snapping happens against the root reference frame in the rect's own
/// spatial-node space, mirroring the scene-build helper this replaces.
pub fn snap_frame_rects(
    prim_store: &mut PrimitiveStore,
    clip_tree: &mut ClipTree,
    spatial_tree: &SpatialTree,
) {
    profile_scope!("snap_frame_rects");

    let root = spatial_tree.root_reference_frame_index();
    let mut snapper = SpaceSnapper::new(root, RasterPixelScale::new(1.0));

    for pic in &mut prim_store.pictures {
        for cluster in &mut pic.prim_list.clusters {
            snapper.set_target_spatial_node(cluster.spatial_node_index, spatial_tree);
            cluster.snapped_bounding_rect = snapper.snap_rect(&cluster.unsnapped_bounding_rect);
        }
    }

    for node in clip_tree.nodes_mut() {
        if node.spatial_node_index == SpatialNodeIndex::INVALID {
            node.snapped_clip_rect = node.unsnapped_clip_rect;
            continue;
        }
        snapper.set_target_spatial_node(node.spatial_node_index, spatial_tree);
        node.snapped_clip_rect = snapper.snap_rect(&node.unsnapped_clip_rect);
    }
}

/// local patch: snaps the prims of a cluster, each with its clip leaf.
///
/// Per-prim clip leaves are snapped against the cluster's spatial node: the
/// leaf's local clip rect lives in the prim's local space, and clusters group
/// prims by spatial node, so the cluster's (resolved) spatial node is the
/// correct snap target. This matters for backdrop-filter capture leaves where
/// the prim's clip-leaf spatial node would otherwise be `UNKNOWN`: the cluster
/// is resolved by `finalize_picture` before this runs.
pub struct PrimSnapper(SpaceSnapper);

impl PrimSnapper {
    pub fn new(spatial_tree: &SpatialTree) -> Self {
        PrimSnapper(SpaceSnapper::new(
            spatial_tree.root_reference_frame_index(),
            RasterPixelScale::new(1.0),
        ))
    }

    pub fn set_cluster(&mut self, cluster: &PrimitiveCluster, spatial_tree: &SpatialTree) {
        self.0.set_target_spatial_node(cluster.spatial_node_index, spatial_tree);
    }

    pub fn snap(
        &self,
        prim_instance: &PrimitiveInstance,
        clip_tree: &mut ClipTree,
        draw: &mut PrimitiveDrawHeader,
    ) {
        draw.snapped_local_rect = self.0.snap_rect(&prim_instance.unsnapped_prim_rect);

        // Picture / tile-cache leaves carry `max_rect`; snapping
        // `max_rect` would overflow through the snapper's transforms,
        // so pass those through unchanged.
        let leaf = clip_tree.get_leaf_mut(prim_instance.clip_leaf_id);
        leaf.snapped_local_clip_rect = if leaf.unsnapped_local_clip_rect == LayoutRect::max_rect() {
            leaf.unsnapped_local_clip_rect
        } else {
            self.0.snap_rect(&leaf.unsnapped_local_clip_rect)
        };
    }
}
