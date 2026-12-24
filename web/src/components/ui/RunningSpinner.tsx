import type { ComponentPropsWithRef } from "react";
import { cn } from "../../utils/cn";

/** "An agent is working on this": the same turning arc in session lists and on to-do cards. */
export function RunningSpinner({
  label, size = "md", className, ...rest
}: Omit<ComponentPropsWithRef<"span">, "children"> & { label: string; size?: "sm" | "md" }) {
  return (
    <span
      role="status"
      aria-label={label}
      className={cn(
        "inline-flex shrink-0 items-center justify-center text-brand",
        size === "sm" ? "size-3" : "size-4",
        className,
      )}
      {...rest}
    >
      <svg
        viewBox="0 0 16 16"
        fill="none"
        aria-hidden="true"
        className="size-full animate-spin motion-reduce:animate-none"
      >
        <circle cx="8" cy="8" r="5.75" stroke="currentColor" strokeWidth="1.75" className="opacity-20" />
        <path
          d="M8 2.25A5.75 5.75 0 0 1 13.75 8"
          stroke="currentColor"
          strokeWidth="1.75"
          strokeLinecap="round"
        />
      </svg>
    </span>
  );
}
