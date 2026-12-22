import { useQuery } from "@tanstack/react-query";
import { ComponentScope } from "../../app/ComponentScope";
import { blockoutApi } from "../../shared/api/blockout";
import { must } from "../../shared/must";
import { BlockoutPanel } from "./BlockoutPanel";

type Props = {
	projectId: string | null;
};

/** 3D：左对象/机位列表，右白模视口。 */
export function BlockoutDesk({ projectId }: Props) {
	const scene = useQuery({
		queryKey: ["blockout", projectId],
		enabled: !!projectId,
		queryFn: () => blockoutApi.get(must(projectId)),
	});

	const objects = scene.data?.data.scene?.objects ?? [];
	const lights = scene.data?.data.scene?.lights ?? [];
	const camera = scene.data?.data.scene?.camera;

	return (
		<>
			<aside className="sidebar blockout-sidebar">
				<div className="section-title">
					白模
					<span>{objects.length} 个对象</span>
				</div>
				{!projectId ? (
					<p className="muted">先选一个工程。</p>
				) : (
					<>
						<div className="bo-side-section">对象</div>
						<ul className="bo-object-list">
							{objects.map((object) => (
								<li key={object.id}>
									<span className={`bo-shape ${object.type}`}>
										{object.type}
									</span>
									<span className="bo-name">{object.name || object.id}</span>
									<span className="muted">
										{object.position
											?.map((value) => value.toFixed(1))
											.join(", ")}
									</span>
								</li>
							))}
						</ul>
						{objects.length === 0 ? (
							<p className="muted">
								还没有对象，右侧输入一句话让 AI 生成白模。
							</p>
						) : null}

						<div className="bo-side-section">灯光 · 机位</div>
						<ul className="bo-object-list">
							<li>
								<span className="bo-shape light">灯</span>
								<span className="bo-name">{lights.length} 盏</span>
							</li>
							<li>
								<span className="bo-shape camera">机</span>
								<span className="bo-name">
									fov {camera?.fov?.toFixed?.(0) ?? "—"}° ·{" "}
									{camera?.position
										?.map((value) => value.toFixed(1))
										.join(", ") ?? "—"}
								</span>
							</li>
						</ul>
					</>
				)}
			</aside>

			<ComponentScope
				as="main"
				componentId="blockout-desk"
				label="3D 白模"
				configCategory="models"
				allowHide={false}
				className="content blockout-desk-content"
			>
				<BlockoutPanel projectId={projectId} />
			</ComponentScope>
		</>
	);
}
