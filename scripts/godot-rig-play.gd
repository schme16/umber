# Plays an exported model's animation in a plain level, to check a rig survived Export to Godot (or
# an FBX export, which Godot imports itself). Prints the nodes, skeletons, animations and what each
# mesh surface wears, then records or shoots what it sees.
#   RIG_SCENE=res://drop/sample.tscn RIG_ANIM=Run RIG_OUT=/abs/frame.png \
#     godot --path target/godot-test --script ../../scripts/godot-rig-play.gd
# As a video: add `--write-movie /abs/out.avi --fixed-fps 30` and RIG_SECONDS=3 (it quits itself).
# RIG_VCOL=1 shows the vertex colours (COLOR_0) as the surface's colour, as a game would with a material that reads them.
# RIG_SHOT_AT is the frame of the still (default 20); RIG_ORBIT=1 turns the camera round the model.
extends SceneTree

var frames := 0
var seconds := 0.0
var cam: Camera3D
var centre := Vector3.ZERO
var radius := 1.0
var player: AnimationPlayer
var meshes_found: Array[Node] = []

func _init() -> void:
	var root3d := Node3D.new()
	get_root().add_child(root3d)
	var env := WorldEnvironment.new()
	var e := Environment.new()
	e.background_mode = Environment.BG_COLOR
	e.background_color = Color(0.16, 0.17, 0.19)
	e.ambient_light_source = Environment.AMBIENT_SOURCE_COLOR
	e.ambient_light_color = Color(0.7, 0.72, 0.78)
	e.ambient_light_energy = 0.8
	e.tonemap_mode = Environment.TONE_MAPPER_ACES
	env.environment = e
	root3d.add_child(env)
	var sun := DirectionalLight3D.new()
	sun.rotation_degrees = Vector3(-50, 35, 0)
	sun.shadow_enabled = true
	root3d.add_child(sun)
	var path := OS.get_environment("RIG_SCENE")
	var model: Node3D = load(path).instantiate()
	root3d.add_child(model)
	_report(model, 0)
	var meshes := model.find_children("*", "MeshInstance3D", true, false)
	for node in meshes:
		var mi: MeshInstance3D = node
		for s in mi.mesh.get_surface_count():
			var mat = mi.get_surface_override_material(s)
			if mat == null:
				mat = mi.mesh.surface_get_material(s)
			print("  surface ", mi.name, "/", s, ": ", mat.get_class() if mat else "none", " ", mat.resource_path if mat else "")
	if OS.get_environment("RIG_VCOL") != "":
		var shown := StandardMaterial3D.new()
		shown.vertex_color_use_as_albedo = true
		shown.roughness = 0.7
		for node in meshes:
			(node as MeshInstance3D).material_override = shown
	var players := model.find_children("*", "AnimationPlayer", true, false)
	if players.size() > 0:
		player = players[0]
		print("animations: ", player.get_animation_list())
		var want := OS.get_environment("RIG_ANIM")
		for a in player.get_animation_list():
			if want == "" or String(a).ends_with(want):
				player.play(a)
				player.get_animation(a).loop_mode = Animation.LOOP_LINEAR
				print("playing ", a, " (", player.get_animation(a).length, " s)")
				break
	cam = Camera3D.new()
	root3d.add_child(cam)
	meshes_found = meshes

func _frame() -> void:
	# Frame what's there as it stands at the start of the animation.
	var meshes := meshes_found
	var box := AABB()
	var first := true
	for node in meshes:
		var mi: MeshInstance3D = node
		# A skinned mesh is drawn where its skeleton puts it, whatever its own node says.
		var b: AABB = mi.get_aabb() if mi.skin != null or mi.get_parent() is Skeleton3D else mi.global_transform * mi.get_aabb()
		box = b if first else box.merge(b)
		first = false
	centre = box.get_center()
	radius = max(box.size.length() * 0.5, 0.01)
	var frame := OS.get_environment("RIG_FRAME")
	if frame != "":
		var f := frame.split(",")
		centre = Vector3(float(f[0]), float(f[1]), float(f[2]))
		radius = float(f[3])
	print("framing ", box)
	cam.far = max(cam.far, radius * 20.0)
	_place(0.0)

func _report(n: Node, depth: int) -> void:
	var line := "  ".repeat(depth) + n.name + " (" + n.get_class() + ")"
	if n is Skeleton3D:
		line += " bones=" + str(n.get_bone_count())
	print(line)
	for c in n.get_children():
		_report(c, depth + 1)

func _place(t: float) -> void:
	var angle := 0.6 + (t * 0.5 if OS.get_environment("RIG_ORBIT") != "" else 0.0)
	var d := radius * 1.9
	var pos := centre + Vector3(sin(angle) * d, radius * 0.5, cos(angle) * d)
	cam.transform = Transform3D(Basis.looking_at(centre - pos), pos)

func _process(delta: float) -> bool:
	frames += 1
	seconds += delta
	if frames == 3:
		_frame()
	if frames >= 3:
		_place(seconds)
	var out := OS.get_environment("RIG_OUT")
	var at := int(OS.get_environment("RIG_SHOT_AT")) if OS.get_environment("RIG_SHOT_AT") != "" else 20
	if out != "" and frames == at:
		get_root().get_texture().get_image().save_png(out)
		return true
	var limit := OS.get_environment("RIG_SECONDS")
	if limit != "" and seconds >= float(limit):
		return true
	return false
