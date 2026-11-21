# Drops res://drop/<name>.tscn into a plain level (sky, sun, camera) and saves what Godot
# renders, to check an Umber export looks as painted. Needs a display (Xvfb is fine).
#   SHOT_SCENE=cube SHOT_OUT=/abs/path.png godot --path target/godot-test --script ../../scripts/godot-scene-shot.gd
extends SceneTree

var frames := 0

func _init() -> void:
	var name := OS.get_environment("SHOT_SCENE")
	if name == "":
		name = "cube"
	var root3d := Node3D.new()
	get_root().add_child(root3d)
	var env := WorldEnvironment.new()
	var e := Environment.new()
	var sky := Sky.new()
	sky.sky_material = ProceduralSkyMaterial.new()
	e.background_mode = Environment.BG_SKY
	e.sky = sky
	e.tonemap_mode = Environment.TONE_MAPPER_ACES
	e.ssao_enabled = true
	env.environment = e
	root3d.add_child(env)
	var sun := DirectionalLight3D.new()
	sun.rotation_degrees = Vector3(-50, 35, 0)
	sun.shadow_enabled = true
	root3d.add_child(sun)
	var model: Node3D = load("res://drop/%s.tscn" % name).instantiate()
	root3d.add_child(model)
	var cam := Camera3D.new()
	root3d.add_child(cam)
	cam.transform = Transform3D(Basis.looking_at(-Vector3(2.2, 1.6, 2.6)), Vector3(2.2, 1.6, 2.6))

func _process(_delta: float) -> bool:
	frames += 1
	if frames == 30:
		var img := get_root().get_texture().get_image()
		img.save_png(OS.get_environment("SHOT_OUT"))
		return true
	return false
