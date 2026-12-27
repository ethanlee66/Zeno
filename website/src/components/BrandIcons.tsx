import { useId } from "react";
import { FolderGit2 } from "lucide-react";
import { AgentIcon, type AgentKind } from "./AgentIcons";

export type ChannelKind =
  | "feishu"
  | "wecom"
  | "dingtalk"
  | "slack"
  | "mail"
  | "github"
  | "gitlab"
  | "cnb"
  | "local"
  | AgentKind
  | "obsidian"
  | "mcp";

export function ZenoMark({
  size = 30,
  className = "",
}: {
  size?: number;
  className?: string;
}) {
  const uid = useId();
  const id = (suffix: string) => `${uid}-${suffix}`;

  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 100 100"
      fill="none"
      xmlns="http://www.w3.org/2000/svg"
      aria-hidden="true"
      className={`shrink-0 select-none ${className}`}
    >
      <defs>
        <clipPath id={id("sq")}>
          <path d="M50 0 C76 0,86 0,93 7 C100 14,100 24,100 50 C100 76,100 86,93 93 C86 100,76 100,50 100 C24 100,14 100,7 93 C0 86,0 76,0 50 C0 24,0 14,7 7 C14 0,24 0,50 0 Z" />
        </clipPath>
        <linearGradient id={id("bg")} x1="20" y1="0" x2="80" y2="100" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="var(--logo-bg-start)" />
          <stop offset="52%" stopColor="var(--logo-bg-mid)" />
          <stop offset="100%" stopColor="var(--logo-bg-end)" />
        </linearGradient>
        <radialGradient id={id("glow")} cx="34" cy="66" r="46" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="var(--logo-glow-start)" stopOpacity="0.85" />
          <stop offset="52%" stopColor="var(--logo-glow-mid)" stopOpacity="0.3" />
          <stop offset="100%" stopColor="var(--logo-bg-end)" stopOpacity="0" />
        </radialGradient>
        <linearGradient id={id("cgrad")} x1="16" y1="24" x2="76" y2="86" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="var(--logo-crescent-start)" />
          <stop offset="48%" stopColor="var(--logo-crescent-mid)" />
          <stop offset="82%" stopColor="var(--logo-crescent-end)" />
          <stop offset="100%" stopColor="var(--logo-crescent-start)" />
        </linearGradient>
        <mask id={id("cmask")}>
          <rect width="100" height="100" fill="white" />
          <circle cx="53.5" cy="46.5" r="39" fill="black" />
        </mask>
        <radialGradient id={id("orb")} cx="52.5" cy="47.5" fx="41" fy="36" r="30" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="var(--logo-orb-0)" />
          <stop offset="52%" stopColor="var(--logo-orb-1)" />
          <stop offset="80%" stopColor="var(--logo-orb-2)" />
          <stop offset="93%" stopColor="var(--logo-orb-3)" />
          <stop offset="100%" stopColor="var(--logo-orb-4)" />
        </radialGradient>
        <radialGradient id={id("oshad")} cx="52.5" cy="51" r="30" gradientUnits="userSpaceOnUse">
          <stop offset="65%" stopColor="var(--logo-shadow)" stopOpacity="0.34" />
          <stop offset="100%" stopColor="var(--logo-shadow)" stopOpacity="0" />
        </radialGradient>
        <linearGradient id={id("eye")} x1="-4" y1="-9" x2="4" y2="9" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="var(--logo-eye-0)" />
          <stop offset="45%" stopColor="var(--logo-eye-1)" />
          <stop offset="100%" stopColor="var(--logo-eye-2)" />
        </linearGradient>
      </defs>
      <g clipPath={`url(#${id("sq")})`}>
        <rect width="100" height="100" fill={`url(#${id("bg")})`} />
        <circle cx="34" cy="66" r="46" fill={`url(#${id("glow")})`} opacity="0.46" />
        <circle cx="49" cy="51" r="38" fill={`url(#${id("cgrad")})`} mask={`url(#${id("cmask")})`} />
        <circle cx="52.5" cy="50.5" r="29.5" fill={`url(#${id("oshad")})`} />
        <circle cx="52.5" cy="47.5" r="27.5" fill={`url(#${id("orb")})`} />
        <g transform="translate(55.2 44.6) rotate(-19)">
          <rect x="-13.6" y="-9.5" width="8.6" height="18.8" rx="4.3" fill={`url(#${id("eye")})`} />
          <rect x="3.8" y="-9.2" width="8.2" height="18.2" rx="4.1" fill={`url(#${id("eye")})`} />
        </g>
        <path
          d="M50 0.75 C75.7 0.75,85.6 0.75,92.47 7.53 C99.25 14.4,99.25 24.3,99.25 50 C99.25 75.7,99.25 85.6,92.47 92.47 C85.6 99.25,75.7 99.25,50 99.25 C24.3 99.25,14.4 99.25,7.53 92.47 C0.75 85.6,0.75 75.7,0.75 50 C0.75 24.3,0.75 14.4,7.53 7.53 C14.4 0.75,24.3 0.75,50 0.75 Z"
          stroke="white"
          strokeOpacity="0.22"
          strokeWidth="1.2"
        />
      </g>
    </svg>
  );
}

export function ZenoGlyph({ className = "h-5 w-5" }: { className?: string }) {
  const uid = useId();
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      xmlns="http://www.w3.org/2000/svg"
      aria-hidden="true"
      className={`shrink-0 ${className}`}
    >
      <defs>
        <mask id={`${uid}-cm`}>
          <rect width="24" height="24" fill="white" />
          <circle cx="13.4" cy="10.6" r="10.9" fill="black" />
        </mask>
        <mask id={`${uid}-em`}>
          <rect width="24" height="24" fill="white" />
          <rect
            x="11.55"
            y="7.9"
            width="2.1"
            height="4.8"
            rx="1.05"
            fill="black"
            transform="rotate(-30 12.6 10.3)"
          />
          <rect
            x="15.35"
            y="6.35"
            width="1.65"
            height="4.2"
            rx="0.82"
            fill="black"
            transform="rotate(-30 16.18 8.45)"
          />
        </mask>
      </defs>
      <circle cx="11.6" cy="12.4" r="10.9" fill="currentColor" mask={`url(#${uid}-cm)`} />
      <circle cx="13.2" cy="10.8" r="7.0" fill="currentColor" mask={`url(#${uid}-em)`} />
    </svg>
  );
}

export function ChannelIcon({
  kind,
  size = 16,
  className = "",
}: {
  kind: ChannelKind;
  size?: number;
  className?: string;
}) {
  switch (kind) {
    case "feishu":
      return (
        <svg width={size} height={size} viewBox="0 0 48 48" fill="none" aria-hidden="true" className={`shrink-0 ${className}`}>
          <path
            d="M10 8c0 1 7 3.5 14.745 16.744 0 0 4.184-4.363 6.255-5.744 1.5-1 2.712-1.332 2.712-1.332C33.712 15.156 29.5 8 28 8z"
            fill="var(--icon-feishu-teal)"
          />
          <path
            d="M43.5 18.5c-1-.667-3.65-1.771-6.5-1.5a15 15 0 0 0-3.288.668S32.5 18 31 19c-2.07 1.38-6.255 5.744-6.255 5.744-1.428 1.397-3.05 2.732-5.245 3.756 0 0 7 3 11.5 3 5.063 0 7-3.5 7-3.5 1.5-3.305 3.5-7 5.5-9.5"
            fill="var(--icon-feishu-navy)"
          />
          <path
            d="M4 17.5v17c0 1 6 5.5 15 5.5 10 0 17.05-7.705 19-12 0 0-1.937 3.5-7 3.5-4.5 0-11.5-3-11.5-3-5.117-2.239-10.03-6.577-12.906-9.117C4.974 17.953 4 17.093 4 17.5"
            fill="var(--icon-feishu-blue)"
          />
        </svg>
      );
    case "wecom":
      return (
        <svg width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden="true" className={`shrink-0 ${className}`}>
          <circle cx="12" cy="12" r="10.5" fill="var(--icon-wecom)" />
          <path
            d="M7.5 11.2c0-2.1 1.9-3.8 4.3-3.8s4.3 1.7 4.3 3.8-1.9 3.8-4.3 3.8c-.6 0-1.2-.1-1.7-.3l-1.9.8.4-1.6c-.7-.7-1.1-1.7-1.1-2.7Z"
            fill="white"
          />
        </svg>
      );
    case "dingtalk":
      return (
        <svg width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden="true" className={`shrink-0 ${className}`}>
          <circle cx="12" cy="12" r="10.5" fill="var(--icon-dingtalk)" />
          <path
            d="M7.8 7.2 16.7 11l-3.6 6.8.7-3h-2.1l.8-2.2-3.4.5c-.8-.6-1.4-1.5-1.3-2.4l3.5.5-3.5-4Z"
            fill="white"
          />
        </svg>
      );
    case "slack":
      return (
        <svg width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden="true" className={`shrink-0 ${className}`}>
          <path
            d="M5.042 15.165a2.528 2.528 0 0 1-2.52 2.523A2.528 2.528 0 0 1 0 15.165a2.527 2.527 0 0 1 2.522-2.52h2.52zm1.271 0a2.527 2.527 0 0 1 2.521-2.52a2.527 2.527 0 0 1 2.521 2.52v6.313A2.528 2.528 0 0 1 8.834 24a2.528 2.528 0 0 1-2.521-2.522z"
            fill="var(--icon-slack-red)"
          />
          <path
            d="M8.834 5.042a2.528 2.528 0 0 1-2.521-2.52A2.528 2.528 0 0 1 8.834 0a2.528 2.528 0 0 1 2.521 2.522v2.52zm0 1.271a2.528 2.528 0 0 1 2.521 2.521a2.528 2.528 0 0 1-2.521 2.521H2.522A2.528 2.528 0 0 1 0 8.834a2.528 2.528 0 0 1 2.522-2.521z"
            fill="var(--icon-slack-blue)"
          />
          <path
            d="M18.956 8.834a2.528 2.528 0 0 1 2.522-2.521A2.528 2.528 0 0 1 24 8.834a2.528 2.528 0 0 1-2.522 2.521h-2.522zm-1.268 0a2.528 2.528 0 0 1-2.523 2.521a2.527 2.527 0 0 1-2.52-2.521V2.522A2.527 2.527 0 0 1 15.165 0a2.528 2.528 0 0 1 2.523 2.522z"
            fill="var(--icon-slack-green)"
          />
          <path
            d="M15.165 18.956a2.528 2.528 0 0 1 2.523 2.522A2.528 2.528 0 0 1 15.165 24a2.527 2.527 0 0 1-2.52-2.522v-2.522zm0-1.268a2.527 2.527 0 0 1-2.52-2.523a2.526 2.526 0 0 1 2.52-2.52h6.313A2.527 2.527 0 0 1 24 15.165a2.528 2.528 0 0 1-2.522 2.523z"
            fill="var(--icon-slack-yellow)"
          />
        </svg>
      );
    case "mail":
      return (
        <svg width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden="true" className={`shrink-0 ${className}`}>
          <rect x="2" y="4" width="20" height="16" rx="3.2" fill="var(--icon-mail-base)" />
          <path
            d="M2.6 6.2A2.6 2.6 0 0 1 5.2 4h13.6a2.6 2.6 0 0 1 2.6 2.2l-8.17 5.72a2.1 2.1 0 0 1-2.46 0L2.6 6.2Z"
            fill="var(--icon-mail-flap)"
          />
          <path
            d="M3.2 6.4 11.08 11.9a1.6 1.6 0 0 0 1.84 0L20.8 6.4"
            stroke="var(--icon-mail-line)"
            strokeWidth="1.5"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </svg>
      );
    case "github":
      return (
        <svg width={size} height={size} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true" className={`shrink-0 text-ink ${className}`}>
          <path d="M12 .297c-6.63 0-12 5.373-12 12c0 5.303 3.438 9.8 8.205 11.385c.6.113.82-.258.82-.577c0-.285-.01-1.04-.015-2.04c-3.338.724-4.042-1.61-4.042-1.61C4.422 18.07 3.633 17.7 3.633 17.7c-1.087-.744.084-.729.084-.729c1.205.084 1.838 1.236 1.838 1.236c1.07 1.835 2.809 1.305 3.495.998c.108-.776.417-1.305.76-1.605c-2.665-.3-5.466-1.332-5.466-5.93c0-1.31.465-2.38 1.235-3.22c-.135-.303-.54-1.523.105-3.176c0 0 1.005-.322 3.3 1.23c.96-.267 1.98-.399 3-.405c1.02.006 2.04.138 3 .405c2.28-1.552 3.285-1.23 3.285-1.23c.645 1.653.24 2.873.12 3.176c.765.84 1.23 1.91 1.23 3.22c0 4.61-2.805 5.625-5.475 5.92c.42.36.81 1.096.81 2.22c0 1.606-.015 2.896-.015 3.286c0 .315.21.69.825.57C20.565 22.092 24 17.592 24 12.297c0-6.627-5.373-12-12-12" />
        </svg>
      );
    case "gitlab":
      return (
        <svg width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden="true" className={`shrink-0 ${className}`}>
          <path d="M12 22.2 21.3 15.4 23 10.2 18.8 1.8 15.9 10.2H8.1L5.2 1.8 1 10.2 2.7 15.4 12 22.2Z" fill="var(--icon-gitlab-orange)" />
          <path d="M12 22.2 8.1 10.2h7.8L12 22.2Z" fill="var(--icon-gitlab-red)" />
          <path d="M12 22.2 2.7 15.4 1 10.2h7.1L12 22.2Zm0 0 9.3-6.8 1.7-5.2h-7.1L12 22.2Z" fill="var(--icon-gitlab-gold)" fillOpacity="0.45" />
        </svg>
      );
    case "cnb":
      return (
        <svg width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden="true" className={`shrink-0 ${className}`}>
          <circle cx="12" cy="12" r="9.5" stroke="var(--icon-cnb)" strokeWidth="2.4" />
          <circle cx="12" cy="12" r="3.6" fill="var(--icon-cnb)" />
        </svg>
      );
    case "claude":
    case "codex":
    case "antigravity":
    case "opencode":
    case "fast":
      return <AgentIcon kind={kind} size={size} className={className} />;
    case "obsidian":
      return (
        <svg width={size} height={size} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true" className={`shrink-0 text-obsidian ${className}`}>
          <path d="M9.643 14.012c.615-.183 1.605-.465 2.745-.534-.684-1.725-.849-3.235-.716-4.579.153-1.552.7-2.847 1.234-3.95.114-.235.223-.454.328-.664.149-.297.289-.577.42-.86.217-.47.378-.885.46-1.27.08-.38.08-.719-.014-1.044-.095-.325-.297-.675-.681-1.06a1.6 1.6 0 00-1.475.36l-4.95 4.453a1.602 1.602 0 00-.512.952l-.427 2.83c.67.592 2.327 2.317 3.335 4.71.09.213.174.432.253.656zM5.855 9.937c-.024.1-.057.197-.099.29L3.14 16.058a1.602 1.602 0 00.313 1.772l4.117 4.24c2.102-3.102 1.795-6.02.835-8.3-.728-1.73-1.832-3.083-2.55-3.833z" />
          <path d="M8.52 22.57c.073.01.146.018.22.02.781.023 2.095.091 3.16.288.87.16 2.593.642 4.011 1.056 1.082.316 2.197-.548 2.354-1.664.115-.814.33-1.735.725-2.58l-.009.004c-.67-1.87-1.523-3.077-2.417-3.847a5.294 5.294 0 00-2.777-1.258c-1.541-.216-2.952.189-3.841.45.532 2.218.368 4.828-1.425 7.53z" />
          <path d="M19.676 18.538a69.072 69.072 0 001.858-2.952.811.811 0 00-.061-.901c-.516-.684-1.504-2.075-2.042-3.362-.554-1.323-.636-3.378-.64-4.378a1.708 1.708 0 00-.359-1.051L15.235 1.83a3.757 3.757 0 01-.076.545c-.107.503-.307 1.004-.536 1.498-.135.29-.29.601-.446.915-.105.21-.21.42-.31.626-.517 1.068-.998 2.227-1.132 3.59-.125 1.262.046 2.73.814 4.484.128.01.257.025.386.043a6.364 6.364 0 013.327 1.506c.916.79 1.743 1.921 2.414 3.5z" />
        </svg>
      );
    case "mcp":
      return (
        <svg width={size} height={size} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true" className={`shrink-0 text-ink ${className}`}>
          <path d="M15.688 2.343a2.588 2.588 0 00-3.61 0l-9.626 9.44a.863.863 0 01-1.203 0 .823.823 0 010-1.18l9.626-9.44a4.313 4.313 0 016.016 0 4.116 4.116 0 011.204 3.54 4.3 4.3 0 013.609 1.18l.05.05a4.115 4.115 0 010 5.9l-8.706 8.537a.274.274 0 000 .393l1.788 1.754a.823.823 0 010 1.18.863.863 0 01-1.203 0l-1.788-1.753a1.92 1.92 0 010-2.754l8.706-8.538a2.47 2.47 0 000-3.54l-.05-.049a2.588 2.588 0 00-3.607-.003l-7.172 7.034-.002.002-.098.097a.863.863 0 01-1.204 0 .823.823 0 010-1.18l7.273-7.133a2.47 2.47 0 00-.003-3.537z" />
          <path d="M14.485 4.703a.823.823 0 000-1.18.863.863 0 00-1.204 0l-7.119 6.982a4.115 4.115 0 000 5.9 4.314 4.314 0 006.016 0l7.12-6.982a.823.823 0 000-1.18.863.863 0 00-1.204 0l-7.119 6.982a2.588 2.588 0 01-3.61 0 2.47 2.47 0 010-3.54l7.12-6.982z" />
        </svg>
      );
    case "local":
    default:
      return <FolderGit2 size={size} aria-hidden="true" className={`shrink-0 text-ink-muted ${className}`} />;
  }
}
