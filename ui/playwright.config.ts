import path from "node:path";
import { defineConfig, devices } from "@playwright/test";

// 多个 worktree 可能同时跑 E2E；允许用环境变量隔离端口和数据目录。
const PORT = Number(process.env.SDW_E2E_PORT ?? 8911);
const TLS_PORT = Number(process.env.SDW_E2E_TLS_PORT ?? PORT + 1000);
const HOME = path.resolve(
	process.env.SDW_E2E_HOME ?? "/tmp/opencode/sdw-v2-e2e",
);
const ROOT =
	path.basename(process.cwd()) === "ui"
		? path.resolve(process.cwd(), "..")
		: process.cwd();
const RUN_DIR = path.join(HOME, "cwd");
const repoPath = (relative: string) => path.join(ROOT, relative);
const quoted = (value: string) => JSON.stringify(value);
const env = [
	"ALIYUN_API_KEY=",
	"BAILIAN_API_KEY=",
	"DASHSCOPE_API_KEY=",
	"ARK_API_KEY=",
	"DOUBAO_API_KEY=",
	"MINIMAX_API_KEY=",
	"DEEPSEEK_API_KEY=",
	`SDW_HOME=${quoted(HOME)}`,
	`SDW_UI_DIR=${quoted(repoPath("ui/dist"))}`,
	`SDW_CONFIG_DEFAULTS=${quoted(repoPath("config/defaults.yaml"))}`,
	`SDW_PRICING=${quoted(repoPath("config/pricing.yaml"))}`,
	`SDW_BUDGET=${quoted(repoPath("config/budget.yaml"))}`,
	`SDW_SOURCES=${quoted(repoPath("config/sources.yaml"))}`,
	`SDW_MODELS_LOCK=${quoted(repoPath("config/models.lock.yaml"))}`,
	`SDW_PLATFORMS=${quoted(repoPath("config/platforms.yaml"))}`,
	`SDW_STYLES=${quoted(repoPath("config/styles.yaml"))}`,
	`SDW_COMFY_WORKFLOWS=${quoted(repoPath("config/comfy-workflows"))}`,
	`SDW_ADDR=127.0.0.1:${PORT}`,
	"SDW_TLS_SELF_SIGNED=1",
	`SDW_TLS_ADDR=127.0.0.1:${TLS_PORT}`,
	"SDW_P2P=0",
	"SDW_RELAY_ENROLL=0",
	"SDW_UPDATE_URL=",
	// 队列取消用例需要确定性停留在 queued；生产默认会自动拉起多个 worker。
	"SDW_WORKER_AUTO=0",
].join(" ");

export default defineConfig({
	testDir: "./tests",
	timeout: 30_000,
	expect: { timeout: 10_000 },
	fullyParallel: false,
	workers: 1,
	reporter: [["list"]],
	use: {
		baseURL: `http://127.0.0.1:${PORT}`,
		trace: "retain-on-failure",
		...devices["Desktop Chrome"],
	},
	webServer: {
		// 在仓库外临时目录启动服务，避免读取仓库 .env；供应商 Key 清空，日志上传保持未配置。
		command: `rm -rf ${quoted(HOME)} && mkdir -p ${quoted(RUN_DIR)} && cd ${quoted(RUN_DIR)} && unset SDW_LOG_UPLOAD_URL SDW_LOG_UPLOAD_TOKEN && ${env} ${quoted(repoPath("target/debug/sdwd"))}`,
		cwd: "..",
		url: `http://127.0.0.1:${PORT}/health`,
		reuseExistingServer: false,
		timeout: 60_000,
		stdout: "pipe",
		stderr: "pipe",
	},
});
