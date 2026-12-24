import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import { configApi } from "../../shared/api/config";

/** 配置 → 审阅：手动导入后自动通过，或保持待审并跳到审阅台。 */
export function ReviewSettingsPanel() {
	const queryClient = useQueryClient();
	const [pendingAutoApprove, setPendingAutoApprove] = useState<boolean | null>(
		null,
	);
	const [pendingAutoCheck, setPendingAutoCheck] = useState<boolean | null>(null);
	const resolved = useQuery({
		queryKey: ["config", "review", "manual_import", "resolve"],
		queryFn: async () =>
			(await configApi.resolve("review", "manual_import", null)).data.value,
	});
	const value =
		resolved.data && typeof resolved.data === "object"
			? (resolved.data as { auto_approve?: unknown })
			: null;
	const autoApprove = pendingAutoApprove ?? value?.auto_approve === true;
	const autoCheckResolved = useQuery({
		queryKey: ["config", "review", "auto_check", "resolve"],
		queryFn: async () =>
			(await configApi.resolve("review", "auto_check", null)).data.value,
	});
	const autoCheckValue =
		autoCheckResolved.data && typeof autoCheckResolved.data === "object"
			? (autoCheckResolved.data as { enabled?: unknown })
			: null;
	const autoCheck = pendingAutoCheck ?? autoCheckValue?.enabled === true;

	const save = useMutation({
		mutationFn: (next: boolean) =>
			configApi.set("review", "manual_import", "global", null, {
				auto_approve: next,
			}),
	});
	const saveAutoCheck = useMutation({
		mutationFn: (next: boolean) =>
			configApi.set("review", "auto_check", "global", null, {
				enabled: next,
			}),
	});

	const updateAutoApprove = async (next: boolean) => {
		setPendingAutoApprove(next);
		try {
			await save.mutateAsync(next);
			await queryClient.invalidateQueries({
				queryKey: ["config", "review", "manual_import", "resolve"],
			});
		} catch {
			// 错误由 mutation 状态展示，finally 会把开关退回服务端值。
		} finally {
			setPendingAutoApprove(null);
		}
	};

	const updateAutoCheck = async (next: boolean) => {
		setPendingAutoCheck(next);
		try {
			await saveAutoCheck.mutateAsync(next);
			await queryClient.invalidateQueries({
				queryKey: ["config", "review", "auto_check", "resolve"],
			});
		} catch {
			// 错误由 mutation 状态展示，finally 会把开关退回服务端值。
		} finally {
			setPendingAutoCheck(null);
		}
	};

	return (
		<main className="main review-settings">
			<header className="project-header">
				<div>
					<h1>审阅</h1>
					<p className="muted">
						控制手动导入素材后的审阅行为；生成结果仍按任务状态进入待审。
					</p>
				</div>
				<span className={`badge ${autoApprove ? "active" : ""}`}>
					{autoApprove ? "自动通过" : "导入后人工审阅"}
				</span>
			</header>

			<section className="panel">
				<div className="section-title">手动导入后</div>
				<div
					className="choice-cards"
					role="radiogroup"
					aria-label="手动导入审阅策略"
				>
					<label className={`choice-card ${!autoApprove ? "on" : ""}`}>
						<input
							type="radio"
							name="manual-import-review"
							value="review"
							checked={!autoApprove}
							data-testid="manual-import-review"
							onChange={() => void updateAutoApprove(false)}
							disabled={save.isPending || resolved.isLoading}
						/>
						<span className="choice-card-body">
							<b>跳到审阅并选中</b>
							<span>
								导入完成后自动打开审阅页，切换到待审并选中刚导入的素材。
							</span>
						</span>
					</label>
					<label className={`choice-card ${autoApprove ? "on" : ""}`}>
						<input
							type="radio"
							name="manual-import-review"
							value="approved"
							checked={autoApprove}
							data-testid="manual-import-auto-approve"
							onChange={() => void updateAutoApprove(true)}
							disabled={save.isPending || resolved.isLoading}
						/>
						<span className="choice-card-body">
							<b>自动审阅通过</b>
							<span>
								导入完成后直接写入系统管理的通过标签，不跳转审阅页。
							</span>
						</span>
					</label>
				</div>
				{resolved.isLoading ? <p className="muted">加载配置…</p> : null}
				{save.isPending ? <p className="muted">保存中…</p> : null}
				{save.isSuccess ? <p className="muted">已保存</p> : null}
				{save.error instanceof Error ? (
					<p className="form-error">{save.error.message}</p>
				) : null}
				{resolved.error instanceof Error ? (
					<p className="form-error">{resolved.error.message}</p>
				) : null}
			</section>

			<section className="panel">
				<div className="section-title">大模型自动检查</div>
				<p className="muted">
					启用后，新进入审阅的图片会直接交给视觉模型检查；视频会按 0.2
					秒间隔抽帧并逐帧检查。每次检查使用独立的内部会话，期间审阅条目显示加载遮蔽，检查结束后才发送系统通知。该功能会持续消耗模型
					Token，并受现有云端预算与花费确认约束。
				</p>
				<label className={`choice-card ${autoCheck ? "on" : ""}`}>
					<input
						type="checkbox"
						checked={autoCheck}
						data-testid="review-auto-check-toggle"
						onChange={(event) =>
							void updateAutoCheck(event.target.checked)
						}
						disabled={saveAutoCheck.isPending || autoCheckResolved.isLoading}
					/>
					<span className="choice-card-body">
						<b>使用大模型自动检查</b>
						<span>
							{autoCheck
								? "已启用：新审阅条目会自动检查，Token 将持续消耗。"
								: "默认关闭：仅使用系统标签和人工审阅，不调用视觉模型。"}
						</span>
					</span>
				</label>
				{autoCheckResolved.isLoading ? (
					<p className="muted">加载配置…</p>
				) : null}
				{saveAutoCheck.isPending ? (
					<p className="muted">保存中…</p>
				) : null}
				{saveAutoCheck.isSuccess ? (
					<p className="muted">已保存</p>
				) : null}
				{saveAutoCheck.error instanceof Error ? (
					<p className="form-error">{saveAutoCheck.error.message}</p>
				) : null}
				{autoCheckResolved.error instanceof Error ? (
					<p className="form-error">{autoCheckResolved.error.message}</p>
				) : null}
			</section>
		</main>
	);
}
