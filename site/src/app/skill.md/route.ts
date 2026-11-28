import { NextResponse } from "next/server";

const SKILL_RAW_URL =
  "https://raw.githubusercontent.com/MiguelMedeiros/pls-agent/main/skills/pls/SKILL.md";

export async function GET() {
  try {
    const res = await fetch(SKILL_RAW_URL, { next: { revalidate: 300 } });
    if (res.ok) {
      const text = await res.text();
      return new NextResponse(text, {
        status: 200,
        headers: {
          "Content-Type": "text/markdown; charset=utf-8",
          "Cache-Control": "public, max-age=300",
        },
      });
    }
  } catch {
    // Fall through to redirect
  }
  return NextResponse.redirect(SKILL_RAW_URL, 307);
}
