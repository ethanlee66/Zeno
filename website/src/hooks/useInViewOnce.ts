import { useEffect, useState, type RefObject } from "react";

/** Turns true the first time `ref` enters the viewport shrunk by `rootMargin`, then stays true. */
export function useInViewOnce(ref: RefObject<Element | null>, rootMargin: string): boolean {
  const [seen, setSeen] = useState(false);

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const observer = new IntersectionObserver(
      (entries) => {
        if (!entries.some((entry) => entry.isIntersecting)) return;
        setSeen(true);
        observer.disconnect();
      },
      { rootMargin }
    );
    observer.observe(el);
    return () => observer.disconnect();
  }, [ref, rootMargin]);

  return seen;
}
