extends Node2D

const SCALE := 64.0
const ORIGIN := Vector2(132, 290)
const RELAY := Vector2(3, 0)
const SENTINEL := Vector2(6, 0)
const EXIT := Vector2(10, 0)

var player := Vector2.ZERO
var health := 3
var collected := false
var completed := false
var hit := false
var random := RandomNumberGenerator.new()
var relay_angle := 0.0
var adapter: Node

func _ready() -> void:
	_set_seed(0)
	if OS.is_debug_build() and OS.get_environment("GAME_RUNTIME_DEV") == "1":
		var path := "res://addons/game_runtime/runtime_adapter.gd"
		if ResourceLoader.exists(path):
			var script: Script = load(path)
			var node: Node = script.new()
			if node.configure({
				"development": true,
				"project_id": "godot-vault",
				"build_id": "godot-demo-v1",
				"runtime_id": OS.get_environment("GAME_RUNTIME_INSTANCE"),
				"role": OS.get_environment("GAME_RUNTIME_ROLE") if OS.has_environment("GAME_RUNTIME_ROLE") else "game",
				"url": OS.get_environment("GAME_RUNTIME_URL"),
				"token": OS.get_environment("GAME_RUNTIME_TOKEN"),
				"viewport": get_viewport(),
				"hooks": {"state": _snapshot, "entities": _entities, "metrics": _metrics, "reset": _reset, "seed": _set_seed,
					"input": true, "logs": true, "coordinate_system": "screen_x_right_y_down_z_zero"},
			}):
				adapter = node
				add_child(node)
			else:
				node.free()
				push_warning("Development adapter could not be configured")
		else:
			push_warning("Development addon not installed; see the example setup")

func _physics_process(_delta: float) -> void:
	var action := ""
	if adapter:
		action = adapter.begin_tick()
	if action.is_empty():
		action = _local_action()
	_tick(action)
	if adapter:
		adapter.end_tick()
	queue_redraw()

func _local_action() -> String:
	if Input.is_physical_key_pressed(KEY_A) or Input.is_physical_key_pressed(KEY_LEFT):
		return "left"
	if Input.is_physical_key_pressed(KEY_D) or Input.is_physical_key_pressed(KEY_RIGHT):
		return "right"
	if Input.is_physical_key_pressed(KEY_W) or Input.is_physical_key_pressed(KEY_UP):
		return "up"
	if Input.is_physical_key_pressed(KEY_S) or Input.is_physical_key_pressed(KEY_DOWN):
		return "down"
	if Input.is_physical_key_pressed(KEY_E):
		return "interact"
	return "idle"

func _unhandled_key_input(event: InputEvent) -> void:
	if event is InputEventKey and event.pressed and not event.echo and event.physical_keycode == KEY_R:
		_reset()

func _tick(action: String) -> void:
	if completed:
		return
	match action:
		"left":
			player.x = maxf(-1.0, player.x - 0.125)
		"right":
			player.x = minf(12.0, player.x + 0.125)
		"up":
			player.y = maxf(-2.5, player.y - 0.125)
		"down":
			player.y = minf(2.5, player.y + 0.125)
	if not hit and player.distance_to(SENTINEL) < 0.8:
		hit = true
		health -= 1
		_log("warn", "Sentinel hit the player")
	if action == "interact" and not collected and player.distance_to(RELAY) < 0.8:
		collected = true
		_log("info", "Relay recovered")
	if action == "interact" and collected and player.distance_to(EXIT) < 0.8:
		completed = true
		_log("info", "Vault exit activated")

func _reset() -> void:
	player = Vector2.ZERO
	health = 3
	collected = false
	completed = false
	hit = false
	_set_seed(0)
	_log("info", "Vault reset")

func _set_seed(value: int) -> void:
	random.seed = value
	relay_angle = random.randf_range(0.0, PI)

func _log(level: String, message: String) -> void:
	if adapter:
		adapter.log_event(level, message)

func _snapshot() -> Dictionary:
	return {"health": health, "collected": collected, "completed": completed, "player_x": player.x, "player_y": player.y, "seed": random.seed}

func _entities() -> Array[Dictionary]:
	var result: Array[Dictionary] = [_entity("player", "Courier", player, 0.28, "player"),
		_entity("exit", "Exit", EXIT, 0.39, "interactable")]
	if not collected:
		result.append(_entity("relay", "Relay", RELAY, 0.26, "interactable"))
	if not hit:
		result.append(_entity("sentinel", "Sentinel", SENTINEL, 0.38, "enemy"))
	return result

func _entity(id: String, label: String, p: Vector2, extent: float, component: String) -> Dictionary:
	return {"id": id, "name": label, "components": [component], "world_position": [p.x, p.y, 0],
		"world_rotation_xyzw": [0, 0, 0, 1],
		"world_bounds": {"min": [p.x - extent, p.y - extent, 0], "max": [p.x + extent, p.y + extent, 0]}}

func _metrics() -> Dictionary:
	var result := {"fps": {"value": Engine.get_frames_per_second(), "unit": "frames/s", "source": "measured"},
		"active_entities": {"value": _entities().size(), "unit": "entities", "source": "measured"}}
	if DisplayServer.get_name() != "headless":
		result.draw_calls = {"value": Performance.get_monitor(Performance.RENDER_TOTAL_DRAW_CALLS_IN_FRAME),
			"unit": "calls", "source": "measured"}
	return result

func _draw() -> void:
	var font := ThemeDB.fallback_font
	draw_string(font, Vector2(42, 34), "FIELD TEST / 02", HORIZONTAL_ALIGNMENT_LEFT, -1, 15, Color("#89bfc8"))
	draw_string(font, Vector2(42, 78), "SIGNAL VAULT", HORIZONTAL_ALIGNMENT_LEFT, -1, 36, Color("#e6f1ff"))
	draw_string(font, Vector2(43, 113), "HEALTH %d/3   /   %s" % [health, _objective()], HORIZONTAL_ALIGNMENT_LEFT, -1, 20, Color("#f8d384"))
	draw_rect(Rect2(40, 130, 880, 330), Color("#233554"))
	for x in range(14):
		draw_line(Vector2(42 + x * 64, 131), Vector2(42 + x * 64, 459), Color("#314868"))
	for y in range(5):
		draw_line(Vector2(41, 137 + y * 64), Vector2(919, 137 + y * 64), Color("#314868"))
	draw_line(Vector2(42, 290), Vector2(918, 290), Color("#5a7097"), 2.0)
	_marker(EXIT, Color("#83eb98"), "EXIT", 25.0)
	if not hit:
		draw_circle(ORIGIN + SENTINEL * SCALE, SCALE * 0.8, Color("#63394e"), false, 2.0)
		_marker(SENTINEL, Color("#fa526a"), "SENTINEL", 24.0)
	if not collected:
		_marker(RELAY, Color("#50dfed"), "RELAY", 16.0)
		var center := ORIGIN + RELAY * SCALE
		draw_line(center, center + Vector2.from_angle(relay_angle) * 14.0, Color("#163d53"), 2.0)
	_marker(player, Color("#ffe3a6"), "", 18.0)
	draw_string(font, ORIGIN + player * SCALE + Vector2(-15, 37), "YOU", HORIZONTAL_ALIGNMENT_LEFT, -1, 14, Color("#ffe3a6"))
	draw_string(font, Vector2(42, 500), "WASD or arrows   /   E interact   /   R restart", HORIZONTAL_ALIGNMENT_LEFT, -1, 18, Color("#bdd2ec"))

func _marker(point: Vector2, color: Color, label: String, radius: float) -> void:
	var p := ORIGIN + point * SCALE
	draw_rect(Rect2(p - Vector2(radius, radius), Vector2(radius * 2, radius * 2)), color)
	if not label.is_empty():
		draw_string(ThemeDB.fallback_font, p + Vector2(-20, -radius - 7), label, HORIZONTAL_ALIGNMENT_LEFT, -1, 14, color)

func _objective() -> String:
	if completed:
		return "EXIT ACTIVATED"
	if collected:
		return "ACTIVATE THE EXIT"
	return "RECOVER THE RELAY"
