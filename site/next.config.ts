import type { NextConfig } from "next";

const isGithubPages = process.env.GITHUB_PAGES === "true";

const nextConfig: NextConfig = {
  output: isGithubPages ? "export" : "standalone",
  basePath: isGithubPages ? "/pls-agent" : "",
  images: isGithubPages ? { unoptimized: true } : undefined,
  poweredByHeader: false,
};

export default nextConfig;
