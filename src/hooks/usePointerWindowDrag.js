import { useCallback, useEffect, useRef } from "react";
import { getWindowOuterPosition, setWindowOuterPosition } from "../services/tauri";

/**
 * Moves a frameless overlay window directly via SetWindowPos (outer position)
 * using pointer capture, bypassing Win32 SC_MOVE / window.start_dragging().
 *
 * When Windows "Show window contents while dragging" (DragFullWindows = 0) is
 * disabled, SC_MOVE draws a white/light wireframe rectangle outside the HWND
 * that WDA_EXCLUDEFROMCAPTURE cannot hide during screen sharing. Moving the
 * HWND directly keeps the window itself excluded from captures while dragging
 * and eliminates the OS wireframe outline without altering global OS settings.
 */
export function usePointerWindowDrag() {
  const dragRef = useRef(null);
  const rafRef = useRef(null);

  const stopDrag = useCallback((el) => {
    const state = dragRef.current;
    if (!state) return;
    dragRef.current = null;
    if (rafRef.current !== null) {
      cancelAnimationFrame(rafRef.current);
      rafRef.current = null;
    }
    const target = el || state.el;
    if (target && state.pointerId !== null) {
      try {
        if (target.hasPointerCapture?.(state.pointerId)) {
          target.releasePointerCapture(state.pointerId);
        }
      } catch {
        // Ignore if capture was already released by the browser
      }
    }
  }, []);

  useEffect(() => {
    return () => stopDrag();
  }, [stopDrag]);

  const onPointerDown = useCallback(async (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const el = e.currentTarget;
    const pointerId = e.pointerId;
    const startScreenX = e.screenX;
    const startScreenY = e.screenY;

    try {
      el.setPointerCapture?.(pointerId);
    } catch {
      // Proceed cleanly if pointer capture is unavailable
    }

    const session = {
      el,
      pointerId,
      startScreenX,
      startScreenY,
      lastScreenX: startScreenX,
      lastScreenY: startScreenY,
      startWinX: 0,
      startWinY: 0,
      scale: window.devicePixelRatio || 1,
      ready: false,
    };
    dragRef.current = session;

    try {
      const [winX, winY, scale] = await getWindowOuterPosition();
      if (dragRef.current !== session) return;
      session.startWinX = winX;
      session.startWinY = winY;
      session.scale = typeof scale === "number" && scale > 0 ? scale : session.scale;
      session.ready = true;
      // Apply any movement that occurred while awaiting initial outer position.
      if (session.lastScreenX !== startScreenX || session.lastScreenY !== startScreenY) {
        const nextX = session.startWinX + Math.round((session.lastScreenX - startScreenX) * session.scale);
        const nextY = session.startWinY + Math.round((session.lastScreenY - startScreenY) * session.scale);
        setWindowOuterPosition(nextX, nextY).catch(() => {});
      }
    } catch {
      if (dragRef.current === session) stopDrag(el);
    }
  }, [stopDrag]);

  const onPointerMove = useCallback((e) => {
    const session = dragRef.current;
    if (!session || session.pointerId !== e.pointerId) return;
    session.lastScreenX = e.screenX;
    session.lastScreenY = e.screenY;
    if (!session.ready || rafRef.current !== null) return;

    rafRef.current = requestAnimationFrame(() => {
      rafRef.current = null;
      const cur = dragRef.current;
      if (!cur || !cur.ready) return;
      const nextX = cur.startWinX + Math.round((cur.lastScreenX - cur.startScreenX) * cur.scale);
      const nextY = cur.startWinY + Math.round((cur.lastScreenY - cur.startScreenY) * cur.scale);
      setWindowOuterPosition(nextX, nextY).catch(() => {});
    });
  }, []);

  const onPointerUp = useCallback((e) => {
    if (dragRef.current?.pointerId === e.pointerId) {
      stopDrag(e.currentTarget);
    }
  }, [stopDrag]);

  return {
    onPointerDown,
    onPointerMove,
    onPointerUp,
    onPointerCancel: onPointerUp,
    onLostPointerCapture: onPointerUp,
  };
}
