# Prints what Godot made of each mesh in an exported scene: vertex count, bone weights a vertex,
# vertex colours, second UVs, shape keys (names, rest weights) and the animations that move them.
#   MESH_SCENE=res://drop/sample.tscn godot --headless --path <project> --script <this file>
extends SceneTree

func _init() -> void:
	var model: Node = load(OS.get_environment("MESH_SCENE")).instantiate()
	get_root().add_child(model)
	for node in model.find_children("*", "MeshInstance3D", true, false):
		var mi: MeshInstance3D = node
		var mesh: ArrayMesh = mi.mesh
		print("mesh ", model.get_path_to(mi), " under ", mi.get_parent().get_class(), " skin=", mi.skin != null)
		for s in mesh.get_surface_count():
			var a := mesh.surface_get_arrays(s)
			var n: int = a[Mesh.ARRAY_VERTEX].size()
			var bones: PackedInt32Array = a[Mesh.ARRAY_BONES] if a[Mesh.ARRAY_BONES] != null else PackedInt32Array()
			var weights: PackedFloat32Array = a[Mesh.ARRAY_WEIGHTS] if a[Mesh.ARRAY_WEIGHTS] != null else PackedFloat32Array()
			var per := bones.size() / n if n > 0 and bones.size() > 0 else 0
			var most := 0
			for v in n:
				var used := 0
				for k in per:
					if weights[v * per + k] > 0.0001:
						used += 1
				most = max(most, used)
			var col = a[Mesh.ARRAY_COLOR]
			var uv2 = a[Mesh.ARRAY_TEX_UV2]
			print("  surface ", s, ": ", n, " vertices, bone slots a vertex ", per, ", most bones used ", most, ", colours ", col.size() if col != null else 0, ", uv2 ", uv2.size() if uv2 != null else 0)
			var mat = mi.get_surface_override_material(s)
			if mat == null:
				mat = mesh.surface_get_material(s)
			print("    material: ", mat.get_class() if mat else "none", " ", mat.resource_path if mat else "", (" emission=" + str(mat.emission_enabled)) if mat is BaseMaterial3D else "")
		print("  shape keys: ", mesh.get_blend_shape_count())
		for b in mesh.get_blend_shape_count():
			print("    ", mesh.get_blend_shape_name(b), " rest ", mi.get_blend_shape_value(b))
	for node in model.find_children("*", "AnimationPlayer", true, false):
		var p: AnimationPlayer = node
		for name in p.get_animation_list():
			var anim := p.get_animation(name)
			var kinds := {}
			for t in anim.get_track_count():
				var path := String(anim.track_get_path(t))
				var kind := "blend shape" if "blend_shapes" in path or anim.track_get_type(t) == Animation.TYPE_BLEND_SHAPE else ("bone" if ":" in path else "node")
				kinds[kind] = kinds.get(kind, 0) + 1
				if kind == "blend shape":
					print("    ", path, " ", anim.track_get_key_count(t), " keys, last ", anim.track_get_key_value(t, anim.track_get_key_count(t) - 1))
					var keys := []
					for k in min(anim.track_get_key_count(t), 8):
						keys.append("%.2fs=%.2f" % [anim.track_get_key_time(t, k), anim.track_get_key_value(t, k)])
					print("      ", " ".join(keys), " interpolation ", anim.track_get_interpolation_type(t))
			print("animation ", name, " ", anim.length, " s: ", kinds)
	quit()
