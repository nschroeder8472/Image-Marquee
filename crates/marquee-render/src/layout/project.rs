//! §5.3's 3D pose: a device plane turned in space and projected back to two
//! dimensions.
//!
//! Numbers in, numbers out. Nothing here knows what a `DrawOp` is, which is
//! what makes the projection assertable against arithmetic rather than against
//! pixels.
//!
//! **Device space** has its origin at the body's centre, +x to the right, +y
//! downward — matching the sheet — and +z toward the viewer. Its unit is the
//! body's *natural* pixel: the catalog's size, before the placement fit. That
//! is what makes one pose read identically at every device class and every
//! `scale`, rather than growing more dramatic as the device is drawn larger.
//!
//! **The camera** sits `focal` in front of the nearest rotated corner rather
//! than in front of the plane, so `d − z ≥ focal > 0` holds for every point by
//! construction. It has to: the schema's own declared ranges reach the
//! degenerate case otherwise — `rotateY: 45°` with `rotateX: 30°` and
//! `focal: 500` puts a corner of a 1320 × 2868 device behind a camera placed at
//! the plane — and out-of-range values only warn (constraint #13), so worse
//! arrives here too. There is no guard against a division by zero because the
//! placement makes one unreachable.

use marquee_scene::{DeviceSide, Point, PoseAngles, Rect};

use crate::layout::ir::Quad;

/// Below this, a turn is not enough to show an edge — §5.3 step 4.
const EXTRUSION_THRESHOLD_DEGREES: f32 = 4.0;

/// How much of its height the device's outline keeps once laid on the ground.
/// A shallow figure: the surface is seen at a glancing angle, so the shadow is
/// a slab of tone under the device rather than a second copy of it.
const GROUND_COMPRESSION: f32 = 0.16;

/// The least clearance the camera may keep. `focal` is a distance in front of
/// the device, and a document is free to say `0`, which would put the camera on
/// the surface it is looking at.
const MIN_FOCAL: f32 = 1.0;

/// A device plane turned in 3D, and the map back onto the sheet.
pub(crate) struct Projection {
    rotation: Rotation,
    /// Camera distance in device space: `focal` plus the nearest corner's reach.
    distance: f32,
    /// Half the body's natural width and height.
    half: (f32, f32),
    /// Device space → sheet space, the same fit the flat placement applies.
    factor: f32,
    centre: Point,
}

impl Projection {
    /// `None` when the pose has no out-of-plane component: a flat device, or
    /// one that is only rolled, needs no projection and the caller has cheaper
    /// ways to draw both (Flow V).
    pub(crate) fn new(angles: PoseAngles, natural: (f32, f32), body: Rect) -> Option<Self> {
        if angles.rotate_y.0 == 0.0 && angles.rotate_x.0 == 0.0 {
            return None;
        }

        let rotation = Rotation::new(angles);
        let half = (natural.0 / 2.0, natural.1 / 2.0);
        let reach = corners(half)
            .into_iter()
            .map(|corner| rotation.apply(corner).z.abs())
            .fold(0.0, f32::max);

        Some(Self {
            rotation,
            distance: angles.focal.max(MIN_FOCAL) + reach,
            half,
            // A `scale` of zero is out of range and only warns, so a body with
            // no width reaches here. Nothing of it is visible either way; the
            // floor only keeps the map from dividing by it.
            factor: (body.w / natural.0.max(f32::EPSILON)).max(f32::EPSILON),
            centre: body.center(),
        })
    }

    /// The front face, clockwise from top-left, in sheet space.
    pub(crate) fn face(&self) -> Quad {
        self.quad(corners(self.half))
    }

    /// Any rectangle of the device's plane, turned with it.
    ///
    /// What a warp actually maps is the rectangle the group's art covers, which
    /// is not the body: buttons sit outside it. Handing the warp the body's own
    /// quad would stretch the art onto it and pull the buttons back in.
    pub(crate) fn quad_of(&self, rect: Rect) -> Quad {
        let corner = |x: f32, y: f32| Vec3 {
            x: (x - self.centre.x) / self.factor,
            y: (y - self.centre.y) / self.factor,
            z: 0.0,
        };
        self.quad([
            corner(rect.x, rect.y),
            corner(rect.right(), rect.y),
            corner(rect.right(), rect.bottom()),
            corner(rect.x, rect.bottom()),
        ])
    }

    /// The side faces that turn toward the camera, at `thickness` depth —
    /// §5.3's "extrude a side face so the slab reads as solid".
    ///
    /// Ordered far to near, so painter's order holds where two of them meet.
    /// Empty when the turn is too slight to show an edge, or the slab has no
    /// depth to show.
    pub(crate) fn side_faces(&self, thickness: f32) -> Vec<SideFace> {
        if thickness <= 0.0 || !self.turned_enough() {
            return Vec::new();
        }

        let front = corners(self.half);
        let back = self.behind(front, thickness);

        let mut visible: Vec<(f32, SideFace)> = SIDES
            .iter()
            .enumerate()
            .filter_map(|(edge, &side)| {
                // An edge is seen when the face it belongs to has turned toward
                // the camera. Asking the *projected* shape instead does not
                // work: perspective makes all four sides recede inside the
                // front face's own outline, where the front face then covers
                // them — visible by winding, invisible in the picture.
                if self.rotation.apply(outward(side)).z <= 0.0 {
                    return None;
                }
                let next = (edge + 1) % front.len();
                let face = [front[edge], front[next], back[next], back[edge]];

                Some((depth(face), SideFace { quad: self.quad(face), side }))
            })
            .collect();

        visible.sort_by(|left, right| left.0.total_cmp(&right.0));
        visible.into_iter().map(|(_, face)| face).collect()
    }

    /// The device's own outline laid down on the ground — what §5.3 step 5
    /// fills dark and blurs into a contact shadow.
    ///
    /// An artistic construction, not physics, and worth being plain about. The
    /// slab's true contact patch is its base, and a device standing upright
    /// touches the ground along a *line*: for any pose without pitch that patch
    /// has zero height on screen, so the shadow the capability promises would
    /// not exist for `tilt-left`, `tilt-right` or `flat`. What product mockups
    /// actually draw — and what §5.3's "project the quad onto the ground plane"
    /// reads as — is the device's outline compressed toward the surface.
    ///
    /// The compression is constant because it stands for the angle the scene is
    /// viewed from, which no pose changes. `elevation` drives how far the
    /// shadow sits from the device, how soft it is and how faint — see
    /// `shadow::contact`.
    pub(crate) fn footprint(&self) -> Quad {
        let face = self.face();
        let ground = face.0.iter().map(|corner| corner.y).fold(f32::NEG_INFINITY, f32::max);

        Quad(face.0.map(|corner| Point {
            x: corner.x,
            y: ground - (ground - corner.y) * GROUND_COMPRESSION,
        }))
    }

    /// What the editor hit-tests and draws handles around: everything the posed
    /// device covers, as an axis-aligned box.
    pub(crate) fn bounds(&self, thickness: f32) -> Rect {
        self.side_faces(thickness)
            .into_iter()
            .map(|face| face.quad.bounds())
            .fold(self.face().bounds(), Rect::union)
    }

    fn turned_enough(&self) -> bool {
        self.rotation.out_of_plane_degrees() > EXTRUSION_THRESHOLD_DEGREES
    }

    /// The same corners, displaced into the screen along the plane's normal.
    fn behind(&self, front: [Vec3; 4], thickness: f32) -> [Vec3; 4] {
        let normal = self.rotation.normal();
        front.map(|corner| Vec3 {
            x: corner.x - normal.x * thickness,
            y: corner.y - normal.y * thickness,
            z: corner.z - normal.z * thickness,
        })
    }

    /// Four points of the unrotated plane, through the rotation and the divide,
    /// onto the sheet.
    fn quad(&self, points: [Vec3; 4]) -> Quad {
        Quad(points.map(|point| self.project(self.rotation.apply(point))))
    }

    fn project(&self, rotated: Vec3) -> Point {
        let scale = self.distance / (self.distance - rotated.z);
        Point {
            x: self.centre.x + rotated.x * scale * self.factor,
            y: self.centre.y + rotated.y * scale * self.factor,
        }
    }
}

/// One extruded edge. Carries no paint — shading is the device's business.
pub(crate) struct SideFace {
    pub quad: Quad,
    pub side: DeviceSide,
}

/// Which edge each corner pair belongs to, in the corner order below.
const SIDES: [DeviceSide; 4] =
    [DeviceSide::Top, DeviceSide::Right, DeviceSide::Bottom, DeviceSide::Left];

/// The plane's corners, clockwise from top-left — the order `Quad` uses
/// everywhere, and the order `SIDES` is indexed by.
fn corners(half: (f32, f32)) -> [Vec3; 4] {
    let (x, y) = half;
    [
        Vec3 { x: -x, y: -y, z: 0.0 },
        Vec3 { x, y: -y, z: 0.0 },
        Vec3 { x, y, z: 0.0 },
        Vec3 { x: -x, y, z: 0.0 },
    ]
}

/// Which way each side of the slab faces before the pose turns it. +y is down,
/// so the top edge faces upward as −y.
fn outward(side: DeviceSide) -> Vec3 {
    let (x, y) = match side {
        DeviceSide::Top => (0.0, -1.0),
        DeviceSide::Right => (1.0, 0.0),
        DeviceSide::Bottom => (0.0, 1.0),
        DeviceSide::Left => (-1.0, 0.0),
    };
    Vec3 { x, y, z: 0.0 }
}

/// How far from the camera a face sits, for ordering. Larger `z` is nearer.
fn depth(face: [Vec3; 4]) -> f32 {
    face.iter().map(|point| point.z).sum::<f32>() / face.len() as f32
}

#[derive(Clone, Copy, Debug)]
struct Vec3 {
    x: f32,
    y: f32,
    z: f32,
}

/// The three angles, precomputed.
///
/// Sign conventions, stated because nothing in the maths reveals them and the
/// preset table depends on them: **negative `rotateY` brings the left edge
/// toward the viewer** (`tilt-left` is −12°), **negative `rotateX` pushes the
/// top edge away** (`lean-back` is −14°), and positive `rotateZ` turns
/// clockwise on screen, matching `Affine::rotate_about`.
struct Rotation {
    yaw: (f32, f32),
    pitch: (f32, f32),
    roll: (f32, f32),
    out_of_plane: f32,
}

impl Rotation {
    fn new(angles: PoseAngles) -> Self {
        Self {
            yaw: angles.rotate_y.0.to_radians().sin_cos(),
            pitch: angles.rotate_x.0.to_radians().sin_cos(),
            roll: angles.rotate_z.0.to_radians().sin_cos(),
            out_of_plane: angles.rotate_y.0.abs().max(angles.rotate_x.0.abs()),
        }
    }

    fn out_of_plane_degrees(&self) -> f32 {
        self.out_of_plane
    }

    /// Yaw, then pitch, then roll.
    fn apply(&self, point: Vec3) -> Vec3 {
        let (sin_yaw, cos_yaw) = self.yaw;
        let yawed = Vec3 {
            x: point.x * cos_yaw - point.z * sin_yaw,
            y: point.y,
            z: point.x * sin_yaw + point.z * cos_yaw,
        };

        let (sin_pitch, cos_pitch) = self.pitch;
        let pitched = Vec3 {
            x: yawed.x,
            y: yawed.y * cos_pitch + yawed.z * sin_pitch,
            z: -yawed.y * sin_pitch + yawed.z * cos_pitch,
        };

        let (sin_roll, cos_roll) = self.roll;
        Vec3 {
            x: pitched.x * cos_roll - pitched.y * sin_roll,
            y: pitched.x * sin_roll + pitched.y * cos_roll,
            z: pitched.z,
        }
    }

    /// Where the plane faces once turned. Unit length, +z toward the viewer.
    fn normal(&self) -> Vec3 {
        self.apply(Vec3 { x: 0.0, y: 0.0, z: 1.0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use marquee_scene::Degrees;

    const NATURAL: (f32, f32) = (1000.0, 2000.0);
    const BODY: Rect = Rect { x: 0.0, y: 0.0, w: 1000.0, h: 2000.0 };

    fn pose(rotate_y: f32, rotate_x: f32, focal: f32) -> PoseAngles {
        PoseAngles {
            rotate_y: Degrees(rotate_y),
            rotate_x: Degrees(rotate_x),
            rotate_z: Degrees(0.0),
            focal,
        }
    }

    fn projection(rotate_y: f32, rotate_x: f32) -> Projection {
        Projection::new(pose(rotate_y, rotate_x, 2000.0), NATURAL, BODY)
            .expect("a turned pose projects")
    }

    fn edge(quad: Quad, from: usize, to: usize) -> f32 {
        let (from, to) = (quad.0[from], quad.0[to]);
        (to.x - from.x).hypot(to.y - from.y)
    }

    /// Corner order is clockwise from top-left, so 0→3 is the left edge and
    /// 1→2 the right.
    fn left_edge(quad: Quad) -> f32 {
        edge(quad, 0, 3)
    }

    fn right_edge(quad: Quad) -> f32 {
        edge(quad, 1, 2)
    }

    #[test]
    fn a_pose_with_no_out_of_plane_angle_needs_no_projection() {
        assert!(Projection::new(pose(0.0, 0.0, 2000.0), NATURAL, BODY).is_none());
    }

    #[test]
    fn a_rolled_but_untilted_pose_still_needs_no_projection() {
        // Roll is affine, and the caller has a cheaper path for it.
        let rolled = PoseAngles { rotate_z: Degrees(30.0), ..pose(0.0, 0.0, 2000.0) };

        assert!(Projection::new(rolled, NATURAL, BODY).is_none());
    }

    #[test]
    fn turning_left_brings_the_left_edge_nearer_than_the_right() {
        // `tilt-left` is −12°, and the edge that comes toward the viewer is the
        // one that projects longer.
        let face = projection(-20.0, 0.0).face();

        assert!(
            left_edge(face) > right_edge(face),
            "left {} should read nearer than right {}",
            left_edge(face),
            right_edge(face)
        );
    }

    #[test]
    fn turning_right_brings_the_right_edge_nearer_than_the_left() {
        let face = projection(20.0, 0.0).face();

        assert!(right_edge(face) > left_edge(face));
    }

    #[test]
    fn leaning_back_pushes_the_top_edge_away() {
        // `lean-back` is −14°: the top recedes, so it projects shorter than the
        // bottom.
        let face = projection(0.0, -20.0).face();

        assert!(edge(face, 0, 1) < edge(face, 3, 2), "the top edge must foreshorten");
    }

    #[test]
    fn a_shorter_focal_length_foreshortens_more() {
        let dramatic = Projection::new(pose(25.0, 0.0, 500.0), NATURAL, BODY).unwrap().face();
        let gentle = Projection::new(pose(25.0, 0.0, 4000.0), NATURAL, BODY).unwrap().face();

        let ratio = |face: Quad| right_edge(face) / left_edge(face);
        assert!(
            ratio(dramatic) > ratio(gentle),
            "500 should read more dramatic than 4000: {} vs {}",
            ratio(dramatic),
            ratio(gentle)
        );
    }

    #[test]
    fn the_camera_stays_in_front_of_the_device_at_every_angle_the_schema_allows() {
        // The schema's extremes, and then past them — `check_ranges` only warns,
        // so a document can hand layout anything.
        for (yaw, pitch, focal) in
            [(45.0, 30.0, 500.0), (-45.0, -30.0, 500.0), (89.0, 89.0, 1.0), (-89.0, 60.0, 0.0)]
        {
            let face = Projection::new(pose(yaw, pitch, focal), NATURAL, BODY)
                .expect("an out-of-plane pose projects")
                .face();

            assert!(
                face.0.iter().all(|corner| corner.x.is_finite() && corner.y.is_finite()),
                "({yaw}, {pitch}, {focal}) produced {face:?}"
            );
        }
    }

    #[test]
    fn the_projection_turns_the_device_in_place_on_the_body_it_was_given() {
        let body = Rect::new(500.0, 300.0, 200.0, 400.0);
        let face = Projection::new(pose(15.0, 0.0, 2000.0), NATURAL, body)
            .expect("a turned pose projects")
            .face();

        // A pure yaw keeps the device symmetrical about its own horizontal
        // midline, so the corners still average to the body's centre height.
        // Their *bounding box* does not — perspective lengthens the near edge
        // and shortens the far one, which is the point of it.
        let mean_y = face.0.iter().map(|corner| corner.y).sum::<f32>() / 4.0;
        assert!(
            (mean_y - body.center().y).abs() < 0.5,
            "{mean_y} should sit on the body's midline at {}",
            body.center().y
        );
        assert!(
            face.bounds().contains(body.center()),
            "the device turns where it stands, not somewhere else"
        );
    }

    #[test]
    fn a_pose_reads_the_same_whatever_size_the_device_is_drawn_at() {
        let large = Projection::new(pose(25.0, 10.0, 1500.0), NATURAL, BODY).unwrap().face();
        let small = Projection::new(
            pose(25.0, 10.0, 1500.0),
            NATURAL,
            Rect::new(0.0, 0.0, BODY.w / 4.0, BODY.h / 4.0),
        )
        .unwrap()
        .face();

        let shape = |face: Quad| right_edge(face) / left_edge(face);
        assert!(
            (shape(large) - shape(small)).abs() < 0.001,
            "the same pose at a quarter the size: {} against {}",
            shape(large),
            shape(small)
        );
    }

    #[test]
    fn a_turn_shows_the_side_that_faces_the_camera() {
        let faces = projection(-20.0, 0.0).side_faces(40.0);

        assert_eq!(faces.len(), 1, "one edge is visible at a pure yaw");
        assert_eq!(faces[0].side, DeviceSide::Left, "turning left shows the left edge");
    }

    #[test]
    fn turning_the_other_way_shows_the_other_side() {
        let faces = projection(20.0, 0.0).side_faces(40.0);

        assert_eq!(faces.iter().map(|face| face.side).collect::<Vec<_>>(), vec![DeviceSide::Right]);
    }

    #[test]
    fn a_yaw_and_a_pitch_together_show_two_edges() {
        let faces = projection(-20.0, 20.0).side_faces(40.0);

        assert_eq!(faces.len(), 2, "a corner-on device shows two of its sides");
    }

    #[test]
    fn a_turn_too_slight_to_read_shows_no_edge() {
        let faces = projection(EXTRUSION_THRESHOLD_DEGREES - 1.0, 0.0).side_faces(40.0);

        assert!(faces.is_empty(), "§5.3 draws no extrusion below the threshold");
    }

    #[test]
    fn a_slab_with_no_depth_shows_no_edge() {
        assert!(projection(30.0, 0.0).side_faces(0.0).is_empty());
    }

    #[test]
    fn side_faces_come_back_far_edge_first() {
        // A hard yaw brings the left edge well forward; a slight pitch brings
        // the bottom forward a little. Both are seen, and the bottom is the
        // further of the two — so it has to be painted first, or the nearer
        // edge is covered by the one behind it.
        let faces = projection(-30.0, -10.0).side_faces(60.0);

        assert_eq!(
            faces.iter().map(|face| face.side).collect::<Vec<_>>(),
            vec![DeviceSide::Bottom, DeviceSide::Left],
            "painter's order runs from the far edge to the near one"
        );
    }

    #[test]
    fn a_visible_edge_is_drawn_on_the_side_it_is_named_for() {
        // Naming the right face and drawing it on the wrong side of the device
        // are two different mistakes, and culling only rules out the first.
        let projection = projection(-30.0, 0.0);
        let face = projection.face().bounds();

        let edges = projection.side_faces(60.0);

        let [edge] = &edges[..] else {
            panic!("a pure yaw shows one edge");
        };
        assert_eq!(edge.side, DeviceSide::Left);
        assert!(
            edge.quad.bounds().center().x < face.center().x,
            "the left edge belongs left of centre: {:?} against a face at {face:?}",
            edge.quad.bounds()
        );
    }

    #[test]
    fn a_deeper_slab_shows_a_wider_edge() {
        let thin = projection(30.0, 0.0).side_faces(20.0);
        let thick = projection(30.0, 0.0).side_faces(80.0);

        assert!(
            thick[0].quad.bounds().w > thin[0].quad.bounds().w,
            "the edge tracks `thickness`"
        );
    }

    #[test]
    fn the_footprint_sits_under_the_device_and_has_area() {
        let projection = projection(0.0, -25.0);
        let face = projection.face();

        let footprint = projection.footprint();

        assert!(
            footprint.bounds().center().y > face.bounds().center().y,
            "a contact patch belongs at the device's foot"
        );
        assert!(footprint.bounds().h > 0.0, "a shadow with no area is not one");
    }

    #[test]
    fn a_pose_without_pitch_still_casts_a_shadow_with_area() {
        // Regression: the footprint was the slab's base, which for a device
        // standing upright is a line — `tilt-left` and `tilt-right` cast
        // nothing at all.
        let footprint = projection(-30.0, 0.0).footprint();

        assert!(footprint.bounds().h > 1.0, "a pure yaw must still put a shadow on the ground");
    }

    #[test]
    fn the_footprint_stays_under_the_device_it_belongs_to() {
        let projection = projection(-30.0, 0.0);

        let footprint = projection.footprint().bounds();

        let face = projection.face().bounds();
        assert!(
            footprint.bottom() <= face.bottom() + 0.01,
            "the shadow lies on the ground the device stands on, not below it"
        );
        assert!(footprint.h < face.h, "and it is flattened onto that ground");
    }

    #[test]
    fn bounds_cover_the_face_and_every_edge_it_shows() {
        let projection = projection(-30.0, 0.0);

        let bounds = projection.bounds(80.0);

        let face = projection.face().bounds();
        let side = projection.side_faces(80.0)[0].quad.bounds();
        assert!(bounds.x <= face.x.min(side.x) && bounds.right() >= face.right().max(side.right()));
        assert!(bounds.y <= face.y.min(side.y) && bounds.bottom() >= face.bottom().max(side.bottom()));
    }
}
