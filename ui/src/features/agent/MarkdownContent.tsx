import { Fragment, type ReactNode } from "react";

type MarkdownBlock =
	| { kind: "paragraph"; text: string }
	| { kind: "heading"; level: number; text: string }
	| { kind: "quote"; text: string }
	| { kind: "code"; language: string; text: string }
	| { kind: "divider" }
	| { kind: "list"; ordered: boolean; items: string[] };

const INLINE_TOKEN =
	/(`[^`\n]+`|\*\*[^*\n]+\*\*|__[^_\n]+__|~~[^~\n]+~~|\*[^*\n]+\*|_[^_\n]+_|!\[[^\]\n]*\]\([^)\n]+\)|\[[^\]\n]+\]\([^)\n]+\))/g;

function safeUrl(raw: string): string | null {
	const value = raw.trim();
	if (!value || /[\p{Cc}\s]/u.test(value)) return null;
	if (
		value.startsWith("https://") ||
		value.startsWith("http://") ||
		value.startsWith("/") ||
		value.startsWith("#")
	) {
		return value;
	}
	return null;
}

function renderInline(source: string, keyPrefix: string): ReactNode[] {
	const nodes: ReactNode[] = [];
	let cursor = 0;
	let tokenIndex = 0;
	for (const match of source.matchAll(INLINE_TOKEN)) {
		const index = match.index ?? 0;
		if (index > cursor) {
			nodes.push(
				<Fragment key={`${keyPrefix}-text-${tokenIndex}`}>
					{source.slice(cursor, index)}
				</Fragment>,
			);
			tokenIndex += 1;
		}
		const token = match[0];
		const key = `${keyPrefix}-token-${tokenIndex}`;
		tokenIndex += 1;
		if (token.startsWith("`") && token.endsWith("`")) {
			nodes.push(<code key={key}>{token.slice(1, -1)}</code>);
		} else if (token.startsWith("**") && token.endsWith("**")) {
			nodes.push(
				<strong key={key}>{renderInline(token.slice(2, -2), key)}</strong>,
			);
		} else if (token.startsWith("__") && token.endsWith("__")) {
			nodes.push(
				<strong key={key}>{renderInline(token.slice(2, -2), key)}</strong>,
			);
		} else if (token.startsWith("~~") && token.endsWith("~~")) {
			nodes.push(<del key={key}>{renderInline(token.slice(2, -2), key)}</del>);
		} else if (token.startsWith("*") && token.endsWith("*")) {
			nodes.push(<em key={key}>{renderInline(token.slice(1, -1), key)}</em>);
		} else if (token.startsWith("_") && token.endsWith("_")) {
			nodes.push(<em key={key}>{renderInline(token.slice(1, -1), key)}</em>);
		} else if (token.startsWith("![")) {
			const close = token.indexOf("](");
			const alt = token.slice(2, close);
			const url = safeUrl(token.slice(close + 2, -1));
			nodes.push(
				url ? (
					<img key={key} src={url} alt={alt} loading="lazy" />
				) : (
					<Fragment key={key}>{token}</Fragment>
				),
			);
		} else if (token.startsWith("[")) {
			const close = token.indexOf("](");
			const label = token.slice(1, close);
			const url = safeUrl(token.slice(close + 2, -1));
			nodes.push(
				url ? (
					<a key={key} href={url} target="_blank" rel="noreferrer noopener">
						{renderInline(label, key)}
					</a>
				) : (
					<Fragment key={key}>{token}</Fragment>
				),
			);
		} else {
			nodes.push(<Fragment key={key}>{token}</Fragment>);
		}
		cursor = index + token.length;
	}
	if (cursor < source.length) {
		nodes.push(
			<Fragment key={`${keyPrefix}-tail-${tokenIndex}`}>
				{source.slice(cursor)}
			</Fragment>,
		);
	}
	return nodes;
}

function isBlockStart(line: string): boolean {
	return (
		/^\s*(```|~~~)/.test(line) ||
		/^\s{0,3}#{1,6}\s+/.test(line) ||
		/^\s{0,3}>\s?/.test(line) ||
		/^\s{0,3}([-*_])(?:\s*\1){2,}\s*$/.test(line) ||
		/^\s*[-*+]\s+/.test(line) ||
		/^\s*\d+[.)]\s+/.test(line)
	);
}

function parseFenceBlock(
	lines: string[],
	start: number,
): { block: MarkdownBlock; next: number } | null {
	const line = lines[start] ?? "";
	const fence = line.match(/^\s*(```+|~~~+)\s*([^\s`]*)\s*$/);
	if (!fence) return null;
	const marker = fence[1]?.[0] ?? "`";
	const language = fence[2] ?? "";
	const body: string[] = [];
	let index = start + 1;
	while (index < lines.length) {
		const next = lines[index] ?? "";
		if (new RegExp(`^\\s*${marker}{3,}\\s*$`).test(next)) {
			index += 1;
			break;
		}
		body.push(next);
		index += 1;
	}
	return {
		block: { kind: "code", language, text: body.join("\n") },
		next: index,
	};
}

function parseHeadingBlock(
	line: string,
): { block: MarkdownBlock; nextLine: boolean } | null {
	const heading = line.match(/^\s{0,3}(#{1,6})\s+(.*)$/);
	if (!heading) return null;
	return {
		block: {
			kind: "heading",
			level: heading[1]?.length ?? 1,
			text: (heading[2] ?? "").replace(/\s+#+\s*$/, ""),
		},
		nextLine: true,
	};
}

function parseQuoteBlock(
	lines: string[],
	start: number,
): { block: MarkdownBlock; next: number } {
	const quote: string[] = [];
	let index = start;
	while (index < lines.length && /^\s{0,3}>\s?/.test(lines[index] ?? "")) {
		quote.push((lines[index] ?? "").replace(/^\s{0,3}>\s?/, ""));
		index += 1;
	}
	return { block: { kind: "quote", text: quote.join("\n") }, next: index };
}

function parseListBlock(
	lines: string[],
	start: number,
	ordered: boolean,
): { block: MarkdownBlock; next: number } {
	const items: string[] = [];
	const pattern = ordered ? /^\s*\d+[.)]\s+(.*)$/ : /^\s*[-*+]\s+(.*)$/;
	let index = start;
	while (index < lines.length) {
		const item = (lines[index] ?? "").match(pattern);
		if (!item) break;
		items.push(item[1] ?? "");
		index += 1;
	}
	return { block: { kind: "list", ordered, items }, next: index };
}

function parseParagraphBlock(
	lines: string[],
	start: number,
): { block: MarkdownBlock; next: number } {
	const paragraph: string[] = [lines[start] ?? ""];
	let index = start + 1;
	while (
		index < lines.length &&
		(lines[index] ?? "").trim() &&
		!isBlockStart(lines[index] ?? "")
	) {
		paragraph.push(lines[index] ?? "");
		index += 1;
	}
	return {
		block: { kind: "paragraph", text: paragraph.join("\n") },
		next: index,
	};
}

function parseBlocks(source: string): MarkdownBlock[] {
	const lines = source.replace(/\r\n?/g, "\n").split("\n");
	const blocks: MarkdownBlock[] = [];
	let index = 0;
	while (index < lines.length) {
		const line = lines[index] ?? "";
		if (!line.trim()) {
			index += 1;
			continue;
		}
		const fence = parseFenceBlock(lines, index);
		if (fence) {
			blocks.push(fence.block);
			index = fence.next;
			continue;
		}
		const heading = parseHeadingBlock(line);
		if (heading) {
			blocks.push(heading.block);
			index += 1;
			continue;
		}
		if (/^\s{0,3}([-*_])(?:\s*\1){2,}\s*$/.test(line)) {
			blocks.push({ kind: "divider" });
			index += 1;
			continue;
		}
		if (/^\s{0,3}>\s?/.test(line)) {
			const quote = parseQuoteBlock(lines, index);
			blocks.push(quote.block);
			index = quote.next;
			continue;
		}
		const unordered = /^\s*[-*+]\s+(.*)$/.test(line);
		const ordered = /^\s*\d+[.)]\s+(.*)$/.test(line);
		if (unordered || ordered) {
			const list = parseListBlock(lines, index, ordered);
			blocks.push(list.block);
			index = list.next;
			continue;
		}
		const paragraph = parseParagraphBlock(lines, index);
		blocks.push(paragraph.block);
		index = paragraph.next;
	}
	return blocks;
}
/** 安全 Markdown：只生成 React 元素，不解释原始 HTML。 */
export function MarkdownContent({ content }: { content: string }) {
	const blocks = parseBlocks(content);
	return (
		<div className="agent-markdown">
			{blocks.map((block, index) => {
				const key = `block-${index}`;
				switch (block.kind) {
					case "heading": {
						const level = Math.min(6, Math.max(1, block.level));
						const Heading = `h${level}` as keyof JSX.IntrinsicElements;
						return <Heading key={key}>{renderInline(block.text, key)}</Heading>;
					}
					case "quote":
						return (
							<blockquote key={key}>{renderInline(block.text, key)}</blockquote>
						);
					case "code":
						return (
							<pre key={key} data-language={block.language || undefined}>
								<code>{block.text}</code>
							</pre>
						);
					case "divider":
						return <hr key={key} />;
					case "list": {
						const List = block.ordered ? "ol" : "ul";
						return (
							<List key={key}>
								{block.items.map((item, itemIndex) => (
									<li key={`${key}-${item}`}>
										{renderInline(item, `${key}-${itemIndex}`)}
									</li>
								))}
							</List>
						);
					}
					default:
						return <p key={key}>{renderInline(block.text, key)}</p>;
				}
			})}
		</div>
	);
}
