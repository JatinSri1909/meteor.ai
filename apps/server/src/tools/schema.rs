use super::*;
pub fn mcp_tool_definitions() -> Value {
    let mut definitions = vec![
        json!({
            "name": "get_scene_info",
            "description": "Inspect the current 3D scene (Z-up right-handed coordinate system): all objects, world bounding boxes, mesh topology counts, active mode (object/edit), modifiers, and undo stack.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "set_mode",
            "description": "Switch between 'object' and 'edit' mode. Entering 'edit' mode targets the active or specified mesh object.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "mode": { "type": "string", "enum": ["object", "edit"] },
                    "object": { "type": "string" }
                },
                "required": ["mode"]
            }
        }),
        json!({
            "name": "add_primitive",
            "description": "Add a mesh primitive (cube, plane, grid, circle, cylinder, cone, uv_sphere, icosphere, torus) in Z-up space.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "type": { "type": "string", "enum": ["cube", "plane", "grid", "circle", "cylinder", "cone", "uv_sphere", "icosphere", "torus"] },
                    "name": { "type": "string" },
                    "location": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 },
                    "rotation_deg": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 },
                    "scale": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 },
                    "size": { "type": "number" },
                    "radius": { "type": "number" },
                    "radius1": { "type": "number" },
                    "radius2": { "type": "number" },
                    "depth": { "type": "number" },
                    "vertices": { "type": "integer" },
                    "segments": { "type": "integer" },
                    "rings": { "type": "integer" },
                    "subdivisions": { "type": "integer" },
                    "major_segments": { "type": "integer" },
                    "minor_segments": { "type": "integer" },
                    "major_radius": { "type": "number" },
                    "minor_radius": { "type": "number" },
                    "cap_ends": { "type": "boolean" }
                },
                "required": ["type"]
            }
        }),
        json!({
            "name": "add_light",
            "description": "Add a scene light (sun, point with omnidirectional cube shadows, or physically sampled area light).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "light_kind": { "type": "string", "enum": ["sun", "point", "area"] },
                    "location": { "type": "array", "items": { "type": "number" } },
                    "rotation_deg": { "type": "array", "items": { "type": "number" } },
                    "color": { "type": "array", "items": { "type": "number" } },
                    "energy": { "type": "number" },
                    "size": { "type": "number" },
                    "size_y": { "type": "number" }
                }
            }
        }),
        json!({
            "name": "add_camera",
            "description": "Add a selectable scene camera object (perspective or orthographic) with optional look-at target.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "location": { "type": "array", "items": { "type": "number" } },
                    "rotation_deg": { "type": "array", "items": { "type": "number" } },
                    "target": { "type": ["array", "null"], "items": { "type": "number" } },
                    "fov_deg": { "type": "number" },
                    "ortho_height": { "type": ["number", "null"] },
                    "near": { "type": "number" },
                    "far": { "type": "number" },
                    "focus_distance": { "type": "number" },
                    "f_stop": { "type": ["number", "null"] },
                    "sensor_height_mm": { "type": "number" },
                    "set_active": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "set_active_camera",
            "description": "Select the active camera object for view=camera rendering and viewport preview (or null to clear).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "camera": { "type": ["string", "null"] }
                },
                "required": ["camera"]
            }
        }),
        json!({
            "name": "object_transform",
            "description": "Transform an object in Object mode, set parent/visibility, apply transforms into mesh geometry, or move origin to geometry center.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "location": { "type": "array", "items": { "type": "number" } },
                    "rotation_deg": { "type": "array", "items": { "type": "number" } },
                    "scale": { "type": "array", "items": { "type": "number" } },
                    "delta": { "type": "boolean" },
                    "visible": { "type": "boolean" },
                    "parent": { "type": ["string", "null"] },
                    "keep_transform": { "type": "boolean" },
                    "apply_transforms": { "type": "boolean" },
                    "origin_to_geometry": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "object_ops",
            "description": "Object-level operations: select_active, select, group, ungroup, rename, reorder, duplicate, delete, join, separate_selected, set_cursor.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "operation": { "type": "string", "enum": ["select_active", "select", "group", "ungroup", "rename", "reorder", "duplicate", "delete", "join", "separate_selected", "set_cursor"] },
                    "object": { "type": "string" },
                    "objects": { "type": "array", "items": { "type": "string" } },
                    "active": { "type": "string" },
                    "action": { "type": "string", "enum": ["set", "add", "remove", "toggle", "clear"] },
                    "parent": { "type": ["string", "null"] },
                    "before": { "type": ["string", "null"] },
                    "keep_transform": { "type": "boolean" },
                    "recursive": { "type": "boolean" },
                    "new_name": { "type": "string" },
                    "offset": { "type": "array", "items": { "type": "number" } },
                    "sources": { "type": "array", "items": { "type": "string" } },
                    "location": { "type": "array", "items": { "type": "number" } }
                },
                "required": ["operation"]
            }
        }),
        json!({
            "name": "select_elements",
            "description": "Edit-mode semantic, spatial, or topological selection (automatically enters Edit mode). Use by_normal, extreme, box, sphere, edge_loop, edge_ring, boundary, linked, more, less, face_group, or by_ids.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "select_mode": { "type": "string", "enum": ["vertex", "edge", "face"] },
                    "action": { "type": "string", "enum": ["set", "add", "subtract", "toggle"] },
                    "query": { "type": "string", "enum": ["all", "none", "invert", "by_ids", "box", "sphere", "by_normal", "extreme", "closest_to", "edge_loop", "edge_ring", "linked", "more", "less", "boundary", "face_group"] },
                    "ids": { "type": "array", "items": { "type": "integer" } },
                    "min": { "type": "array", "items": { "type": "number" } },
                    "max": { "type": "array", "items": { "type": "number" } },
                    "center": { "type": "array", "items": { "type": "number" } },
                    "radius": { "type": "number" },
                    "direction": { "type": ["array", "string"] },
                    "max_angle_deg": { "type": "number" },
                    "axis": { "type": "string", "enum": ["x", "y", "z"] },
                    "tolerance": { "type": "number" },
                    "point": { "type": "array", "items": { "type": "number" } },
                    "count": { "type": "integer" },
                    "seed_edge": { "type": "integer" },
                    "name": { "type": "string" },
                    "world_space": { "type": "boolean" }
                },
                "required": ["query"]
            }
        }),
        json!({
            "name": "get_selection_info",
            "description": "Get detailed info about current Edit-mode selection (counts, centroid, average normal, AABB, element IDs).",
            "inputSchema": {
                "type": "object",
                "properties": { "object": { "type": "string" } }
            }
        }),
        json!({
            "name": "extrude_region",
            "description": "Extrude Region (E key): extrudes selected faces/edges/verts along normal and/or offset, with optional cap scale and per-face individual extrude.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "along_normal": { "type": "number" },
                    "offset": { "type": "array", "items": { "type": "number" } },
                    "scale": { "type": "number" },
                    "individual": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "inset_faces",
            "description": "Inset Faces (I key): insets selected faces with thickness and optional depth.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "thickness": { "type": "number" },
                    "depth": { "type": "number" },
                    "individual": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "bevel",
            "description": "Bevel (Ctrl+B): chamfers or rounds selected edges (or vertices in Vertex mode) with offset and segment count.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "offset": { "type": "number" },
                    "segments": { "type": "integer" },
                    "profile": { "type": "number" }
                }
            }
        }),
        json!({
            "name": "loop_cut",
            "description": "Loop Cut (Ctrl+R): inserts edge loops across a quad strip starting from seed_edge or the edge closest to near_point.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "seed_edge": { "type": "integer" },
                    "near_point": { "type": "array", "items": { "type": "number" } },
                    "cuts": { "type": "integer" },
                    "slide": { "type": "number" }
                }
            }
        }),
        json!({
            "name": "subdivide",
            "description": "Subdivide selected faces with optional spherical smoothness.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "cuts": { "type": "integer" },
                    "smoothness": { "type": "number" }
                }
            }
        }),
        json!({
            "name": "bridge_edge_loops",
            "description": "Bridge two selected edge loops OR two disconnected opposing faces (auto-opens faces and bridges their boundary loops) with quad segments.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "segments": { "type": "integer" },
                    "twist": { "type": "integer" }
                }
            }
        }),
        json!({
            "name": "transform_selection",
            "description": "Translate, rotate, or scale selected Edit-mode geometry around a pivot (median, individual_origins, origin, cursor, custom), with optional Proportional Editing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "translate": { "type": "array", "items": { "type": "number" } },
                    "rotate_deg": { "type": "array", "items": { "type": "number" } },
                    "scale": { "type": "array", "items": { "type": "number" } },
                    "pivot": { "type": "object" },
                    "proportional": {
                        "type": "object",
                        "properties": {
                            "radius": { "type": "number" },
                            "falloff": { "type": "string", "enum": ["smooth", "sphere", "root", "linear", "sharp", "constant"] }
                        }
                    }
                }
            }
        }),
        json!({
            "name": "mesh_ops",
            "description": "Additional Edit-mode operators: make_face (F), merge_vertices (M), delete (X), smooth_vertices, to_sphere, flatten, poke_faces, triangulate, recalculate_normals, flip_normals, spin (lathe profile edges), box_project_uvs, shade_smooth, assign_face_group.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "operation": { "type": "string", "enum": ["make_face", "merge_vertices", "delete", "smooth_vertices", "to_sphere", "flatten", "poke_faces", "triangulate", "recalculate_normals", "flip_normals", "spin", "box_project_uvs", "shade_smooth", "assign_face_group", "set_edge_crease", "symmetrize_x", "edge_slide", "vert_slide", "grid_fill", "mark_seam", "unwrap_uvs", "uv_overlap_check"] },
                    "method": { "type": "string", "enum": ["lscm", "abf"] },
                    "clamp": { "type": "boolean" },
                    "direction": { "type": "array", "items": { "type": "number" } },
                    "span": { "type": "integer" },
                    "clear": { "type": "boolean" },
                    "margin": { "type": "number" },
                    "target": { "type": "string", "enum": ["vertices", "edges", "faces", "only_faces", "dissolve"] },
                    "merge_mode": { "type": "object" },
                    "axis": { "type": "string", "enum": ["x", "y", "z"] },
                    "iterations": { "type": "integer" },
                    "factor": { "type": "number" },
                    "offset": { "type": "number" },
                    "steps": { "type": "integer" },
                    "angle_deg": { "type": "number" },
                    "center": { "type": "array", "items": { "type": "number" } },
                    "smooth": { "type": "boolean" },
                    "only_selected": { "type": "boolean" },
                    "inside": { "type": "boolean" },
                    "scale": { "type": "number" },
                    "group_name": { "type": "string" }
                },
                "required": ["operation"]
            }
        }),
        json!({
            "name": "add_modifier",
            "description": "Add a non-destructive modifier: mirror, subdivision_surface, solidify, array, bevel, boolean, or multires (hierarchical sculpt levels).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "type": { "type": "string", "enum": ["mirror", "subdivision_surface", "solidify", "array", "bevel", "boolean", "multires"] },
                    "axis_x": { "type": "boolean" },
                    "axis_y": { "type": "boolean" },
                    "axis_z": { "type": "boolean" },
                    "bisect": { "type": "boolean" },
                    "merge_threshold": { "type": "number" },
                    "levels": { "type": "integer" },
                    "sculpt_level": { "type": "integer" },
                    "smooth": { "type": "boolean" },
                    "thickness": { "type": "number" },
                    "offset": { "type": "number" },
                    "count": { "type": "integer" },
                    "relative_offset": { "type": "array", "items": { "type": "number" } },
                    "constant_offset": { "type": "array", "items": { "type": "number" } },
                    "radial_angle_deg": { "type": "number" },
                    "radial_axis": { "type": "string", "enum": ["x", "y", "z"] },
                    "width": { "type": "number" },
                    "segments": { "type": "integer" },
                    "angle_limit_deg": { "type": "number" },
                    "operation": { "type": "string", "enum": ["union", "difference", "intersection"] },
                    "target_object": { "type": "string" }
                },
                "required": ["type"]
            }
        }),
        json!({
            "name": "modifier_ops",
            "description": "Apply or remove a modifier by index, or manage Multiresolution levels (subdivide, set_level, delete_higher, apply_base).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "operation": { "type": "string", "enum": ["apply", "remove", "subdivide", "set_level", "delete_higher", "apply_base"] },
                    "index": { "type": "integer" },
                    "level": { "type": "integer", "minimum": 0, "maximum": 4 }
                },
                "required": ["operation"]
            }
        }),
        json!({
            "name": "set_material",
            "description": "Create or update a PBR material with procedural textures (wood, checker, noise, voronoi), normal/bump maps, alpha blending/mask, transmission/IOR, and subsurface scattering.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "material_name": { "type": "string" },
                    "base_color": { "type": "array", "items": { "type": "number" } },
                    "metallic": { "type": "number" },
                    "roughness": { "type": "number" },
                    "emissive": { "type": "array", "items": { "type": "number" } },
                    "texture": { "type": ["object", "null"] },
                    "normal_map": { "type": ["object", "null"] },
                    "normal_strength": { "type": "number" },
                    "bump_map": { "type": ["object", "null"] },
                    "bump_strength": { "type": "number" },
                    "alpha_mode": { "type": ["string", "object"] },
                    "alpha_cutoff": { "type": "number" },
                    "transmission": { "type": "number" },
                    "ior": { "type": "number" },
                    "subsurface": { "type": "number" },
                    "subsurface_color": { "type": "array", "items": { "type": "number" } },
                    "absorption_color": { "type": ["array", "null"], "minItems": 3, "maxItems": 3, "items": { "type": "number", "minimum": 0, "maximum": 1 } },
                    "absorption_distance": { "type": ["number", "null"], "exclusiveMinimum": 0 },
                    "subsurface_radius": { "type": ["array", "null"], "minItems": 3, "maxItems": 3, "items": { "type": "number", "exclusiveMinimum": 0 } },
                    "assign_to_object": { "type": "string" },
                    "assign_to_selection": { "type": "boolean" }
                },
                "required": ["material_name"]
            }
        }),
        json!({
            "name": "undo",
            "description": "Undo the last modeling action.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "redo",
            "description": "Redo a previously undone action.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "checkpoint",
            "description": "Save or restore a named scene checkpoint.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "operation": { "type": "string", "enum": ["save", "restore"] },
                    "name": { "type": "string" }
                },
                "required": ["operation", "name"]
            }
        }),
        json!({
            "name": "pick_surface",
            "description": "Convert pixels in a single render_viewport image to world-space points on the requested object's evaluated mesh. Use the same camera and unchanged scene. Misses return null.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "camera": {
                        "type": "object",
                        "properties": {
                            "view": { "enum": ["camera", "front", "back", "left", "right", "top", "bottom", "iso", "perspective"] },
                            "width": { "type": "integer", "minimum": 128, "maximum": 2048 },
                            "height": { "type": "integer", "minimum": 128, "maximum": 2048 },
                            "eye": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 },
                            "target": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 }
                        },
                        "required": ["view"]
                    },
                    "pixels": {
                        "description": "Zero-based pixel coordinates measured from the top left, in [x,y] order.",
                        "type": "array", "minItems": 1, "maxItems": 256,
                        "items": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2 }
                    }
                },
                "required": ["camera", "pixels"]
            }
        }),
        json!({
            "name": "render_viewport",
            "description": "Render a PNG snapshot. Raster supports modeling overlays. Path tracing renders a solid single view with global illumination.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "engine": { "type": "string", "enum": ["raster", "path_tracer"], "default": "raster" },
                    "backend": { "type": "string", "enum": ["cpu", "auto", "gpu"], "default": "cpu" },
                    "denoise": { "type": "boolean", "default": false },
                    "samples": { "type": "integer", "minimum": 1, "maximum": 4096, "default": 32 },
                    "max_bounces": { "type": "integer", "minimum": 1, "maximum": 64, "default": 8 },
                    "seed": { "type": "integer", "minimum": 0, "maximum": 4294967295u32, "default": 0 },
                    "view": { "type": "string", "enum": ["camera", "quad", "perspective", "front", "back", "right", "left", "top", "bottom", "iso"] },
                    "shading": { "type": "string", "enum": ["solid", "solid_wireframe", "wireframe"] },
                    "width": { "type": "integer" },
                    "height": { "type": "integer" },
                    "eye": { "type": "array", "items": { "type": "number" } },
                    "target": { "type": "array", "items": { "type": "number" } },
                    "camera_object": { "type": "string" },
                    "show_grid": { "type": "boolean" },
                    "show_axes": { "type": "boolean" },
                    "cavity": { "type": "boolean" },
                    "rim_shading": { "type": "boolean" },
                    "save_path": { "type": "string" },
                    "passes": { "type": "array", "items": { "type": "string", "enum": ["beauty", "object_id", "depth", "normal", "albedo", "roughness", "uv"] } },
                    "output_dir": { "type": "string" },
                    "include_stats": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "export_model",
            "description": "Export the current scene to binary glTF (.glb), Wavefront (.obj), or scene JSON (.json).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "format": { "type": "string", "enum": ["glb", "obj", "json"] },
                    "path": { "type": "string" }
                },
                "required": ["format", "path"]
            }
        }),
        json!({
            "name": "import_file",
            "description": "Import a Wavefront OBJ, binary glTF GLB, or saved JSON scene.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "format": { "type": "string", "enum": ["obj", "glb", "json"] },
                    "path": { "type": "string" }
                },
                "required": ["format", "path"]
            }
        }),
        json!({
            "name": "sculpt_stroke",
            "description": "Sculpt-Mode brush stroke along a 3D polyline with optional X-symmetry, surface-ray snapping, and Dyntopo dynamic subdivision. Brushes: draw, clay, crease, grab, snake_hook, inflate, flatten, pinch, smooth, mask.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "brush": { "type": "string", "enum": ["draw", "clay", "crease", "grab", "snake_hook", "inflate", "flatten", "pinch", "smooth", "mask"] },
                    "points": { "type": "array", "items": { "type": "array", "items": { "type": "number" } } },
                    "radius": { "type": "number" },
                    "strength": { "type": "number" },
                    "invert": { "type": "boolean" },
                    "symmetry_x": { "type": "boolean" },
                    "world_space": { "type": "boolean" },
                    "snap_to_surface": { "type": "boolean" },
                    "ray_origin": { "type": "array", "items": { "type": "number" } },
                    "dyntopo": { "type": "boolean" },
                    "dyntopo_detail": { "type": "number" }
                },
                "required": ["brush", "points"]
            }
        }),
        json!({
            "name": "voxel_remesh",
            "description": "Rebuild closed overlapping shells as a quad mesh using narrow-band SDF + Surface Nets (up to 256 voxels per axis). Use blend_iterations during blockout to soften their joins, then sculpt fine details.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "voxel_size": { "type": "number" },
                    "smooth_iterations": { "type": "integer", "minimum": 0, "maximum": 10, "default": 1 },
                    "blend_iterations": { "type": "integer", "minimum": 0, "maximum": 8, "default": 0 },
                    "max_resolution": { "type": "integer", "minimum": 16, "maximum": 256, "default": 256 }
                }
            }
        }),
        json!({
            "name": "sculpt_mask",
            "description": "Manage the vertex sculpt mask on a mesh (clear, invert, fill, or smooth). Masked vertices (mask=1.0) are protected from sculpt brushes and dyntopo.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "operation": { "type": "string", "enum": ["clear", "invert", "fill", "smooth"] },
                    "value": { "type": "number" },
                    "iterations": { "type": "integer" }
                },
                "required": ["operation"]
            }
        }),
        json!({
            "name": "add_curve_mesh",
            "description": "Create a smooth tapered Catmull-Rom curve/tube/ribbon mesh (ideal for organic hair locks, eyebrows, eyelids, tentacles, pipes, handles) with optional mirror_x.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "points": { "type": "array", "items": { "type": "array", "items": { "type": "number" } } },
                    "radii": { "type": "array", "items": { "type": "number" } },
                    "radius": { "type": "number" },
                    "taper_start": { "type": "number" },
                    "taper_end": { "type": "number" },
                    "aspect_y": { "type": "number" },
                    "steps_per_segment": { "type": "integer" },
                    "ring_segments": { "type": "integer" },
                    "cap_ends": { "type": "boolean" },
                    "smooth": { "type": "boolean" },
                    "up_hint": { "type": "array", "items": { "type": "number" } },
                    "mirror_x": { "type": "boolean" },
                    "location": { "type": "array", "items": { "type": "number" } }
                },
                "required": ["points"]
            }
        }),
        json!({
            "name": "shrinkwrap",
            "description": "Snap vertices of an object cleanly onto the surface of target_object with an offset (e.g. wrap hair cap, clothing, or eyebrows onto head).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "target_object": { "type": "string" },
                    "offset": { "type": "number" },
                    "only_selected": { "type": "boolean" }
                },
                "required": ["target_object"]
            }
        }),
        json!({
            "name": "bisect_mesh",
            "description": "Planar slice cut across a mesh along (plane_co, plane_no), with optional clear_inner, clear_outer, and fill (caps the cut cross-section).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "plane_co": { "type": "array", "items": { "type": "number" } },
                    "plane_no": { "type": "array", "items": { "type": "number" } },
                    "clear_inner": { "type": "boolean" },
                    "clear_outer": { "type": "boolean" },
                    "fill": { "type": "boolean" },
                    "only_selected": { "type": "boolean" }
                },
                "required": ["plane_co", "plane_no"]
            }
        }),
        json!({
            "name": "knife_cut",
            "description": "Freeform or view-projected knife cut along a 3D polyline with occlusion/cut-through control and arbitrary interior face endpoints.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "points": { "type": "array", "items": { "type": "array", "items": { "type": "number" } } },
                    "world_space": { "type": "boolean" },
                    "only_selected": { "type": "boolean" },
                    "view_dir": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 },
                    "occlude_geometry": { "type": "boolean" }
                },
                "required": ["points"]
            }
        }),
        json!({
            "name": "add_curve",
            "description": "Create a live editable Bezier Curve object with bevel profile (circle, square, ribbon, or custom 2D points), handles, taper, and cyclic support.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "points": { "type": "array", "items": { "type": "array", "items": { "type": "number" } } },
                    "bezier_points": { "type": "array", "items": { "type": "object" } },
                    "cyclic": { "type": "boolean" },
                    "resolution": { "type": "integer" },
                    "bevel_depth": { "type": "number" },
                    "aspect_y": { "type": "number" },
                    "taper_start": { "type": "number" },
                    "taper_end": { "type": "number" },
                    "cap_ends": { "type": "boolean" },
                    "smooth": { "type": "boolean" },
                    "up_hint": { "type": "array", "items": { "type": "number" } },
                    "profile": { "type": "object" },
                    "location": { "type": "array", "items": { "type": "number" } },
                    "rotation_deg": { "type": "array", "items": { "type": "number" } },
                    "scale": { "type": "array", "items": { "type": "number" } }
                }
            }
        }),
        json!({
            "name": "edit_curve",
            "description": "Modify a live editable Curve object's Bezier control points/handles, bevel_depth, resolution, profile, taper, or cyclic flag.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "bezier_points": { "type": "array", "items": { "type": "object" } },
                    "update_point": { "type": "object" },
                    "cyclic": { "type": "boolean" },
                    "resolution": { "type": "integer" },
                    "bevel_depth": { "type": "number" },
                    "aspect_y": { "type": "number" },
                    "taper_start": { "type": "number" },
                    "taper_end": { "type": "number" },
                    "cap_ends": { "type": "boolean" },
                    "smooth": { "type": "boolean" },
                    "profile": { "type": "object" }
                }
            }
        }),
        json!({
            "name": "convert_curve_to_mesh",
            "description": "Bake a live editable Curve object into an editable BMesh object.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" }
                }
            }
        }),
    ];
    references::register(&mut definitions);
    production::register(&mut definitions);
    rigging::register(&mut definitions);
    render_jobs::register(&mut definitions);
    Value::Array(definitions)
}
