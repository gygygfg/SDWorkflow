import type { KeyboardEvent, PointerEvent, RefObject } from 'react';

export const SIDEBAR_MIN = 180;
export const SIDEBAR_MAX = 520;
export const SIDEBAR_DEFAULT = 252;
export const AGENT_MIN = 240;
export const AGENT_MAX = 620;
export const AGENT_DEFAULT = 322;

/** 读持久化宽度；越界/损坏时回落到默认值，避免布局被坏数据撑坏。 */
export function readStoredWidth(
  key: string,
  fallback: number,
  min: number,
  max: number,
): number {
  try {
    const raw = Number(window.localStorage.getItem(key));
    return Number.isFinite(raw) && raw >= min && raw <= max ? Math.round(raw) : fallback;
  } catch {
    return fallback;
  }
}

type Props = {
  side: 'left' | 'right';
  label: string;
  layoutRef: RefObject<HTMLDivElement | null>;
  widthRef: { current: number };
  cssVar: '--sidebar-w' | '--agent-w';
  storageKey: string;
  fallback: number;
  min: number;
  max: number;
};

/**
 * 分栏拖拽条：按住拖动改 CSS 变量，松手才写 localStorage。
 * 拖动过程直接改 DOM，不触发 React 重渲染，时间轴/预览不会被拖卡。
 */
export function Splitter({
  side,
  label,
  layoutRef,
  widthRef,
  cssVar,
  storageKey,
  fallback,
  min,
  max,
}: Props) {
  const apply = (value: number) => {
    const clamped = Math.max(min, Math.min(max, Math.round(value)));
    widthRef.current = clamped;
    layoutRef.current?.style.setProperty(cssVar, `${clamped}px`);
    return clamped;
  };

  const persist = () => {
    try {
      window.localStorage.setItem(storageKey, String(widthRef.current));
    } catch {
      // 隐私模式写不进去就只在本次会话生效。
    }
  };

  const onPointerDown = (event: PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    event.preventDefault();
    const startX = event.clientX;
    const startWidth = widthRef.current;
    const move = (moveEvent: globalThis.PointerEvent) => {
      const delta = side === 'left' ? moveEvent.clientX - startX : startX - moveEvent.clientX;
      apply(startWidth + delta);
    };
    const up = () => {
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', up);
      window.removeEventListener('pointercancel', up);
      document.body.classList.remove('col-resizing');
      persist();
    };
    document.body.classList.add('col-resizing');
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', up);
    window.addEventListener('pointercancel', up);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return;
    event.preventDefault();
    const step = event.shiftKey ? 48 : 16;
    const direction = event.key === 'ArrowRight' ? 1 : -1;
    apply(widthRef.current + (side === 'left' ? direction : -direction) * step);
    persist();
  };

  return (
    <div
      className={`splitter ${side}`}
      role="separator"
      aria-orientation="vertical"
      aria-label={label}
      data-testid={`splitter-${side}`}
      tabIndex={0}
      title={`${label}：拖动调整宽度，双击复位，方向键微调`}
      onPointerDown={onPointerDown}
      onKeyDown={onKeyDown}
      onDoubleClick={() => {
        apply(fallback);
        persist();
      }}
    />
  );
}
