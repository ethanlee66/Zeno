/** Added and removed lines, like `+17 −5`. */
export function LineCounts({ additions, deletions }: { additions: number; deletions: number }) {
  return (
    <span className="shrink-0 whitespace-nowrap text-xs tabular-nums">
      <span className="text-live-ink">+{additions}</span> <span className="text-danger-ink">−{deletions}</span>
    </span>
  );
}
