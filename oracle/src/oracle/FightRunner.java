package oracle;

import java.io.BufferedReader;
import java.io.FileDescriptor;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStreamReader;
import java.io.PrintStream;
import java.io.PrintWriter;
import java.io.StringWriter;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;

import com.leekwars.generator.Generator;
import com.leekwars.generator.Log;
import com.leekwars.generator.leek.RegisterManager;
import com.leekwars.generator.outcome.Outcome;
import com.leekwars.generator.scenario.EntityInfo;
import com.leekwars.generator.scenario.FarmerInfo;
import com.leekwars.generator.scenario.Scenario;
import com.leekwars.generator.scenario.TeamInfo;
import com.leekwars.generator.state.Entity;

import leekscript.compiler.LeekScript;
import tools.jackson.core.JacksonException;
import tools.jackson.databind.JsonNode;
import tools.jackson.databind.json.JsonMapper;
import tools.jackson.databind.node.ArrayNode;
import tools.jackson.databind.node.ObjectNode;

/**
 * Fight oracle runner: reads one scenario per line on stdin (our format, see oracle/README.md),
 * runs it through the official generator, writes one JSON line per scenario on stdout: the fight
 * record in the site's `fight/get` format, the AI logs, the operations of each AI run, the
 * registers written, the winner.
 *
 * Game data is read by upstream from `data/` in the working directory. Anything upstream prints
 * on stdout goes to stderr: stdout carries the protocol only.
 */
public final class FightRunner {

	private static final JsonMapper JSON = JsonMapper.builder().build();

	/** Exit code when a fight cannot be stopped: the driver restarts the process. */
	private static final int EXIT_STUCK = 3;

	private static final List<String> FIGHT_TYPES = List.of("solo", "farmer", "team", "battle_royale", "boss", "war", "chest_hunt", "colossus");
	private static final List<String> CONTEXTS = List.of("test", "challenge", "garden", "tournament", "ai_tournament", "battle_royale");

	private FightRunner() {}

	public static void main(String[] args) throws IOException {
		long defaultTimeout = 60_000;
		for (int i = 0; i < args.length; i++) {
			if (args[i].equals("--timeout-ms") && i + 1 < args.length) {
				defaultTimeout = Long.parseLong(args[++i]);
			} else {
				System.err.println("usage: FightRunner [--timeout-ms N] < scenarios.jsonl");
				System.exit(2);
			}
		}

		var out = new PrintStream(new FileOutputStream(FileDescriptor.out), false, StandardCharsets.UTF_8);
		System.setOut(System.err);
		Log.enable(false);

		var generator = new Generator();
		// No disk cache: compiled AIs stay in upstream's in-memory cache, keyed by file identity
		generator.setCache(false);
		// Versions not yet public (v5) are open to every farmer
		LeekScript.setUnreleasedAccess(owner -> true);

		ExecutorService executor = Executors.newSingleThreadExecutor(task -> {
			var thread = new Thread(task, "oracle-fight");
			thread.setDaemon(true);
			return thread;
		});
		var in = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
		String line;
		while ((line = in.readLine()) != null) {
			if (line.isBlank()) continue;
			JsonNode request;
			try {
				request = JSON.readTree(line);
			} catch (JacksonException e) {
				var response = emptyResponse(null);
				response.put("exception", "BAD_REQUEST: " + e.getOriginalMessage());
				emit(out, response);
				continue;
			}
			long timeout = request.path("timeout_ms").asLong(defaultTimeout);
			Future<ObjectNode> future = executor.submit(() -> run(generator, request));
			ObjectNode response;
			boolean stuck = false;
			try {
				response = future.get(timeout, TimeUnit.MILLISECONDS);
			} catch (TimeoutException e) {
				// A fight cannot be stopped from outside: answer, then let the driver restart us
				response = emptyResponse(request.get("id"));
				response.put("exception", "TIMEOUT");
				stuck = true;
			} catch (ExecutionException | InterruptedException e) {
				response = emptyResponse(request.get("id"));
				response.put("exception", "ORACLE_ERROR: " + stackTrace(e.getCause() != null ? e.getCause() : e));
			}
			if (stuck) response.put("fatal", true);
			emit(out, response);
			if (stuck) {
				out.flush();
				Runtime.getRuntime().halt(EXIT_STUCK);
			}
		}
		executor.shutdownNow();
		out.flush();
		System.exit(0);
	}

	private static void emit(PrintStream out, ObjectNode response) {
		out.println(JSON.writeValueAsString(response));
		out.flush();
	}

	private static ObjectNode emptyResponse(JsonNode id) {
		var response = JSON.createObjectNode();
		if (id == null) response.putNull("id");
		else response.set("id", id);
		response.putNull("record");
		response.putNull("winner");
		response.putNull("exception");
		return response;
	}

	private static String stackTrace(Throwable e) {
		var writer = new StringWriter();
		e.printStackTrace(new PrintWriter(writer));
		var text = writer.toString();
		return text.length() > 4000 ? text.substring(0, 4000) + "…" : text;
	}

	/** Bad scenario: reported to the caller, not a crash. */
	private static final class BadRequest extends RuntimeException {
		BadRequest(String message) {
			super(message);
		}
	}

	/** A code by name (index in `names`) or by number. */
	private static int code(JsonNode node, List<String> names, int fallback, String what) {
		if (node == null || node.isNull() || node.isMissingNode()) return fallback;
		if (node.isNumber()) return node.intValue();
		int index = names.indexOf(node.asString());
		if (index < 0) throw new BadRequest("unknown " + what + " `" + node.asString() + "`");
		return index;
	}

	/** Registers kept in memory for one fight: given by the scenario, collected at the end. */
	private static final class Registers implements RegisterManager {
		final Map<Integer, String> input = new HashMap<>();
		final Map<Integer, String> saved = new TreeMap<>();

		@Override
		public String getRegisters(int leek) {
			return input.get(leek);
		}

		@Override
		public void saveRegisters(int leek, String values, boolean isNew) {
			saved.put(leek, values);
		}
	}

	/** One entity of the scenario, as given and as handed to upstream. */
	private record Leek(int team, ObjectNode source, EntityInfo info) {}

	private static ObjectNode run(Generator generator, JsonNode request) {
		var response = emptyResponse(request.get("id"));
		long start = System.nanoTime();
		try {
			fight(generator, request, response);
		} catch (BadRequest e) {
			response.put("exception", "BAD_REQUEST: " + e.getMessage());
		} catch (RuntimeException | StackOverflowError e) {
			response.put("exception", "ORACLE_ERROR: " + stackTrace(e));
		}
		response.put("time_ms", (System.nanoTime() - start) / 1_000_000);
		return response;
	}

	private static void fight(Generator generator, JsonNode request, ObjectNode response) {
		var scenario = new Scenario();
		scenario.seed = request.path("seed").asInt(1);
		scenario.type = code(request.get("type"), FIGHT_TYPES, 0, "fight type");
		scenario.context = code(request.get("context"), CONTEXTS, 2, "context");
		scenario.maxTurns = request.path("max_turns").asInt(64);
		scenario.drawCheckLife = request.path("draw_check_life").asBoolean(false);
		scenario.fightID = request.path("fight_id").asInt(0);
		var map = request.get("map");
		if (map != null && !map.isNull()) {
			if (!map.isObject()) throw new BadRequest("`map` must be an object");
			scenario.map = (ObjectNode) map.deepCopy();
		}

		var teams = request.path("teams");
		if (!teams.isArray() || teams.isEmpty()) throw new BadRequest("`teams` must be a non-empty array");

		var registers = new Registers();
		var files = new HashMap<Integer, Map<String, String>>();
		var leeks = new ArrayList<Leek>();
		int nextId = 1;
		for (int t = 0; t < teams.size(); t++) {
			var team = teams.get(t);
			int teamId = team.path("id").asInt(0);
			if (teamId > 0) {
				var info = new TeamInfo();
				info.id = teamId;
				info.name = team.path("name").asString("Team " + teamId);
				scenario.teams.put(teamId, info);
			}
			var entities = new ArrayList<EntityInfo>();
			for (var source : team.path("entities")) {
				if (!source.isObject()) throw new BadRequest("an entity must be an object");
				var leek = entityJson((ObjectNode) source, t, teamId, nextId++);
				var info = new EntityInfo(leek);
				// Upstream's host sets the type (its JSON constructor makes leeks).
				if (isTurret(source)) info.type = Entity.TYPE_TURRET;
				info.aiOwner = info.farmer;
				var ai = source.get("ai");
				if (ai != null && !ai.isNull()) setAI(info, ai, files);
				var stored = source.get("registers");
				if (stored != null && !stored.isNull()) {
					if (!stored.isObject()) throw new BadRequest("`registers` must be an object");
					registers.input.put(info.id, stored.toString());
				}
				entities.add(info);
				leeks.add(new Leek(t, (ObjectNode) source, info));
			}
			scenario.entities.add(entities);
		}

		// Farmers: those given, plus one per farmer id the entities name
		var farmers = new LinkedHashMap<Integer, FarmerInfo>();
		for (var source : request.path("farmers")) {
			var farmer = new FarmerInfo();
			farmer.id = source.path("id").asInt();
			farmer.name = source.path("name").asString("Farmer " + farmer.id);
			farmer.country = source.path("country").asString("fr");
			farmers.put(farmer.id, farmer);
		}
		for (var leek : leeks) {
			int id = leek.info().farmer;
			if (id > 0 && !farmers.containsKey(id)) {
				var farmer = new FarmerInfo();
				farmer.id = id;
				farmer.name = "Farmer " + id;
				farmer.country = "fr";
				farmers.put(id, farmer);
			}
		}
		scenario.farmers.putAll(farmers);

		LeekScript.setFileSystem(new MemoryFileSystem(files));
		var recorder = new TurnRecorder();
		Outcome outcome = generator.runScenario(scenario, null, registers, recorder);

		if (outcome.exception != null) {
			response.put("exception", stackTrace(outcome.exception));
		}
		if (outcome.fight == null) return;

		var data = outcome.fight.toJSON();
		response.put("winner", outcome.winner);
		response.put("duration", outcome.duration);

		// Fight ids: the log only knows those, the scenario only the leek ids
		var fightIds = JSON.createObjectNode();
		var fight = recorder.fight();
		if (fight != null) {
			for (var entity : fight.getState().getEntities().values()) {
				if (!entity.isSummon()) fightIds.put(String.valueOf(entity.getId()), entity.getFId());
			}
		}
		response.set("fight_ids", fightIds);
		response.set("record", record(request, scenario, leeks, farmers, outcome, data));

		// Logs as upstream keys them (by AI owner, i.e. farmer), then split by entity
		var logs = JSON.createObjectNode();
		var aiLogs = new TreeMap<Integer, ArrayNode>();
		for (var entry : outcome.logs.entrySet()) {
			var farmerLog = entry.getValue().toJSON();
			logs.set(String.valueOf(entry.getKey()), farmerLog);
			for (var action : farmerLog.properties()) {
				int index = Integer.parseInt(action.getKey());
				for (var log : action.getValue()) {
					var line = JSON.createArrayNode();
					line.add(index);
					for (int i = 1; i < log.size(); i++) line.add(log.get(i));
					aiLogs.computeIfAbsent(log.get(0).intValue(), k -> JSON.createArrayNode()).add(line);
				}
			}
		}
		response.set("logs", logs);
		var byEntity = JSON.createObjectNode();
		for (var entry : aiLogs.entrySet()) byEntity.set(String.valueOf(entry.getKey()), entry.getValue());
		response.set("ai_logs", byEntity);

		var turnOps = JSON.createArrayNode();
		for (var run : recorder.runs()) {
			var item = JSON.createArrayNode();
			item.add(run.turn());
			item.add(run.entity());
			item.add(run.operations());
			turnOps.add(item);
		}
		response.set("turn_ops", turnOps);

		var saved = JSON.createObjectNode();
		for (var entry : registers.saved.entrySet()) {
			saved.set(String.valueOf(entry.getKey()), JSON.readTree(entry.getValue()));
		}
		response.set("registers", saved);
	}

	/** Whether a scenario entity is a turret: `"type": "turret"` or its `ENTITY_TURRET` code, 3. */
	private static boolean isTurret(JsonNode source) {
		var type = source.get("type");
		if (type == null || type.isNull()) return false;
		return type.isNumber() ? type.intValue() == 3 : "turret".equals(type.asString());
	}

	/** Upstream's scenario JSON for one entity, with our defaults (a turret: named `turret`, no farmer). */
	private static ObjectNode entityJson(ObjectNode source, int team, int teamId, int defaultId) {
		var e = JSON.createObjectNode();
		boolean turret = isTurret(source);
		e.put("id", source.path("id").asInt(defaultId));
		e.put("name", source.path("name").asString(turret ? "turret" : "Leek " + e.get("id").intValue()));
		e.put("farmer", source.path("farmer").asInt(turret ? -1 : team + 1));
		e.put("team", teamId);
		e.put("level", source.path("level").asInt(1));
		e.put("life", source.path("life").asInt(100));
		e.put("tp", source.path("tp").asInt(10));
		e.put("mp", source.path("mp").asInt(3));
		e.put("frequency", source.path("frequency").asInt(100));
		e.put("cores", source.path("cores").asInt(1));
		e.put("ram", source.path("ram").asInt(6));
		for (var stat : List.of("strength", "wisdom", "agility", "resistance", "science", "magic")) {
			e.put(stat, source.path(stat).asInt(0));
		}
		for (var list : List.of("weapons", "chips")) {
			var items = source.get(list);
			if (items != null && !items.isNull()) {
				if (!items.isArray()) throw new BadRequest("`" + list + "` must be an array of ids");
				e.set(list, items.deepCopy());
			}
		}
		var cell = source.get("cell");
		if (cell != null && !cell.isNull()) e.put("cell", cell.intValue());
		return e;
	}

	/**
	 * The entity's AI: `{"entry", "files", "version", "strict"}` (or `"code"` for a one-file AI).
	 * Files go to the farmer's root; two leeks of a farmer may share files, not disagree on them.
	 */
	private static void setAI(EntityInfo info, JsonNode ai, Map<Integer, Map<String, String>> files) {
		if (!ai.isObject()) throw new BadRequest("`ai` must be an object");
		var own = new LinkedHashMap<String, String>();
		if (ai.has("code")) own.put(ai.path("entry").asString("main.leek"), ai.get("code").asString());
		for (var file : ai.path("files").properties()) own.put(file.getKey(), file.getValue().asString());
		var entry = ai.path("entry").asString(own.size() == 1 ? own.keySet().iterator().next() : "main.leek");
		if (!own.containsKey(entry)) throw new BadRequest("AI entry `" + entry + "` is not among its files");
		var farmerFiles = files.computeIfAbsent(info.aiOwner, k -> new HashMap<>());
		for (var file : own.entrySet()) {
			var previous = farmerFiles.putIfAbsent(file.getKey(), file.getValue());
			if (previous != null && !previous.equals(file.getValue())) {
				throw new BadRequest("farmer " + info.aiOwner + " has two different files `" + file.getKey() + "`");
			}
		}
		info.ai = entry;
		info.ai_path = entry;
		info.ai_version = ai.path("version").asInt(LeekScript.LATEST_VERSION);
		info.ai_strict = ai.path("strict").asBoolean(false);
	}

	/** The fight as the site's `fight/get` returns it, from what the scenario and outcome know. */
	private static ObjectNode record(JsonNode request, Scenario scenario, List<Leek> leeks, Map<Integer, FarmerInfo> farmers, Outcome outcome, ObjectNode data) {
		var record = JSON.createObjectNode();
		int win = outcome.winner >= 0 ? outcome.winner + 1 : 0;
		record.put("id", scenario.fightID);
		record.put("type", scenario.type);
		record.put("context", scenario.context);
		record.put("status", 2);
		record.put("winner", win);
		record.putNull("starter");
		record.put("seed", scenario.seed);
		record.put("date", 0);
		record.put("year", 0);
		record.put("tournament", -1);
		record.put("views", 0);
		var dead = data.path("dead");
		for (int side = 1; side <= 2; side++) {
			var summary = record.putArray("leeks" + side);
			var report = JSON.createArrayNode();
			var sideFarmers = JSON.createObjectNode();
			for (var leek : leeks) {
				// Side 1: the first team; side 2: all the others (battle royale)
				if ((leek.team() == 0) != (side == 1)) continue;
				var info = leek.info();
				// Turrets are on neither side, as on the site.
				if (info.type == Entity.TYPE_TURRET) continue;
				var item = summary.addObject();
				item.put("id", info.id);
				item.put("name", info.name);
				item.put("level", info.level);
				if (info.farmer > 0) item.put("farmer", info.farmer);
				var result = report.addObject();
				result.put("id", info.id);
				result.put("name", info.name);
				result.put("level", info.level);
				result.put("dead", dead.path(String.valueOf(info.id)).asBoolean(false));
				var farmer = farmers.get(info.farmer);
				if (farmer != null) {
					var f = sideFarmers.putObject(String.valueOf(farmer.id));
					f.put("id", farmer.id);
					f.put("name", farmer.name);
				}
			}
			record.set("farmers" + side, sideFarmers);
			var teamNode = request.path("teams").path(side - 1);
			int teamId = teamNode.path("id").asInt(0);
			if (teamId > 0 && scenario.teams.containsKey(teamId)) {
				record.put("team" + side + "_name", scenario.teams.get(teamId).name);
			}
			record.set("report_leeks" + side, report);
		}
		var report = record.putObject("report");
		report.put("duration", outcome.duration);
		report.put("win", win);
		report.set("leeks1", record.remove("report_leeks1"));
		report.set("leeks2", record.remove("report_leeks2"));
		record.set("data", data);
		record.putArray("trophies");
		record.putArray("comments");
		return record;
	}
}
