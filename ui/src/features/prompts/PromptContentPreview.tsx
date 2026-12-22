import type {
	CharacterCard,
	PromptLanguage,
	PromptPlan,
	PromptProvider,
	PromptRefine,
	StyleCard,
} from "../../shared/api/types";
import { CharacterThumb } from "../characters/CharacterPanel";
import { StyleThumb } from "../styles/StyleThumb";

type Props = {
	provider: PromptProvider;
	language: PromptLanguage;
	aspectRatio: string;
	subject: string;
	action: string;
	camera: string;
	lighting: string;
	style: string;
	negative: string;
	projectSummary?: string | null;
	selectedStyle?: StyleCard;
	characters: CharacterCard[];
	plan?: PromptPlan;
	refinement?: PromptRefine;
};

export function PromptContentPreview({
	provider,
	language,
	aspectRatio,
	subject,
	action,
	camera,
	lighting,
	style,
	negative,
	projectSummary,
	selectedStyle,
	characters,
	plan,
	refinement,
}: Props) {
	const fields = [
		{ label: "主体", value: subject.trim(), wide: true },
		{ label: "动作", value: action.trim() },
		{ label: "镜头", value: camera.trim() },
		{ label: "光线", value: lighting.trim() },
		{ label: "风格", value: style.trim(), wide: true },
		{ label: "额外负面词", value: negative.trim(), wide: true },
	].filter((field) => field.value);
	const output = refinement?.prompt?.trim() || plan?.positive?.trim() || "";
	const outputNegative =
		refinement?.plan?.negative?.trim() || plan?.negative?.trim() || "";
	const resultMode = refinement ? "已细化" : plan ? "已编译" : null;
	const hasVisual = Boolean(selectedStyle || characters.length > 0);
	const hasContent = Boolean(
		projectSummary ||
			output ||
			fields.length > 0 ||
			selectedStyle ||
			characters.length > 0,
	);
	const filledCount =
		fields.length +
		Number(Boolean(projectSummary)) +
		Number(Boolean(selectedStyle)) +
		characters.length +
		Number(Boolean(output));

	return (
		<section
			className="panel content-preview-card prompt-content-preview"
			data-testid="prompt-content-preview"
		>
			<header className="content-preview-head">
				<div className="content-preview-title">
					<strong>内容预览</strong>
					<span className="muted">提示词</span>
				</div>
				<span className={`badge${resultMode ? " active" : ""}`}>
					{resultMode ?? `${filledCount} 项`}
				</span>
			</header>

			{!hasContent ? (
				<div
					className="content-preview-empty"
					data-testid="prompt-preview-empty"
				>
					<strong>暂无提示词内容</strong>
					<span className="muted">当前还没有输入或编译结果</span>
				</div>
			) : (
				<>
					<div className="content-preview-meta">
						<span className="badge">提供方 {provider}</span>
						<span className="badge">
							{language === "zh" ? "中文" : "English"}
						</span>
						<span className="badge">画幅 {aspectRatio.trim() || "16:9"}</span>
					</div>

					{projectSummary ? (
						<div className="prompt-preview-context">
							<span
								className="content-preview-kicker"
								data-testid="prompt-preview-context-kicker"
							>
								自动引用项目设定
							</span>
							<span className="content-preview-value">{projectSummary}</span>
						</div>
					) : null}

					{hasVisual ? (
						<div className="content-preview-visual prompt-preview-visual">
							{selectedStyle ? (
								<div className="content-preview-style">
									<StyleThumb
										card={selectedStyle}
										className="content-preview-style-thumb"
										alt={`${selectedStyle.name} 风格缩略图`}
									/>
									<div className="content-preview-style-copy">
										<span className="content-preview-kicker">风格卡</span>
										<strong>{selectedStyle.name}</strong>
										{selectedStyle.summary ? (
											<span className="muted">{selectedStyle.summary}</span>
										) : null}
									</div>
								</div>
							) : null}

							{characters.length > 0 ? (
								<div className="content-preview-characters">
									<span className="content-preview-kicker">角色卡</span>
									<div className="content-preview-character-list">
										{characters.map((card) => (
											<span key={card.id} className="content-preview-character">
												<CharacterThumb
													card={card}
													className="content-preview-character-thumb"
												/>
												<span>{card.name}</span>
											</span>
										))}
									</div>
								</div>
							) : null}
						</div>
					) : null}

					{fields.length > 0 ? (
						<section
							className="content-preview-section"
							data-testid="prompt-preview-fields"
						>
							<h3>提示词输入</h3>
							<dl className="content-preview-grid">
								{fields.map((field) => (
									<div
										key={field.label}
										className={`content-preview-field${
											field.wide ? " wide" : ""
										}`}
									>
										<dt>{field.label}</dt>
										<dd>{field.value}</dd>
									</div>
								))}
							</dl>
						</section>
					) : null}

					{output ? (
						<section
							className="content-preview-section"
							data-testid="prompt-preview-output"
						>
							<h3 data-testid="prompt-preview-output-title">
								{refinement ? "AI 循环细化结果" : "确定性编译结果"}
							</h3>
							<pre className="content-preview-text">{output}</pre>
							{outputNegative ? (
								<div className="content-preview-negative">
									<strong>负面：</strong>
									<span>{outputNegative}</span>
								</div>
							) : null}
						</section>
					) : null}
				</>
			)}
		</section>
	);
}
