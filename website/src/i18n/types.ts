import type { ChannelKind } from "../components/BrandIcons";

export interface EcosystemItem {
  id: ChannelKind;
  name: string;
  badge?: string;
}

export interface SiteCopy {
  nav: {
    workflow: string;
    deliverables: string;
    ecosystem: string;
    security: string;
    quickstart: string;
    faq: string;
    download: string;
    themeLabel: string;
    langLabel: string;
  };
  hero: {
    titleLine1: string;
    titleLine2: string;
    subtitle: string;
    ctaMac: string;
    ctaWin: string;
  };
  funnel: {
    heading: string;
    /** Unit shown after the live count before and after filtering. */
    countBefore: string;
    countAfter: string;
    /** One sentence per scroll step: collect, filter, decide. */
    steps: [string, string, string];
    signals: Array<{ source: ChannelKind; text: string; muted?: boolean }>;
    decisions: Array<{
      source: ChannelKind;
      sender: string;
      domain: string;
      domainTone: "work" | "side" | "personal";
      priority: string;
      age: string;
      summary: string;
    }>;
  };
  deliverables: {
    heading: string;
    subheading: string;
    cards: Array<{
      tag: string;
      title: string;
      description: string;
      source: ChannelKind;
      sender: string;
      channel: string;
      inbound: string;
      trace: string[];
      artifactLabel: string;
      artifactMeta: string;
      artifactBody: string;
      actionPrimary: string;
      actionSecondary: string;
    }>;
  };
  ecosystem: {
    heading: string;
    subheading: string;
    viewAll: string;
    dialogTitle: string;
    closeLabel: string;
    groups: Array<{
      title: string;
      note?: string;
      items: EcosystemItem[];
    }>;
  };
  control: {
    heading: string;
    subheading: string;
    gateTitle: string;
    gateChannel: string;
    gateDone: string;
    gateWaiting: string;
    gateDraft: string;
    gatePrimary: string;
    gateSecondary: string;
    pillars: Array<{
      title: string;
      body: string;
    }>;
  };
  quickstart: {
    heading: string;
    subheading: string;
    badge: string;
    priceMain: string;
    priceUnit: string;
    bullets: string[];
    tabs: Array<{
      id: "mac" | "win" | "cli";
      label: string;
      note: string;
      command: string;
    }>;
    copyBtn: string;
    copiedBtn: string;
    releasesCta: string;
  };
  faq: {
    heading: string;
    items: Array<{ q: string; a: string }>;
  };
  footer: {
    closingTitle: string;
    closingCta: string;
    colProduct: string;
    colArchitecture: string;
    linksProduct: Array<{ label: string; href: string }>;
    linksArch: Array<{
      label: string;
      href: string;
      repoKey?: "docsUrl" | "securityUrl" | "licenseUrl";
    }>;
    copyright: string;
    license: string;
  };
}
