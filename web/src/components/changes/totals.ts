import type { ChangedRepo } from "../../types";

export interface ChangesTotals { files: number; additions: number; deletions: number }

export function changesTotals(repos: ChangedRepo[]): ChangesTotals {
  const sum = (of: (r: ChangedRepo) => number) => repos.reduce((n, r) => n + of(r), 0);
  return { files: sum((r) => r.total_files), additions: sum((r) => r.additions), deletions: sum((r) => r.deletions) };
}
