import type { NextConfig } from "next";

const nextConfig: NextConfig = {
  devIndicators: false,
  poweredByHeader: false,
  // One page needs little CSS, and without a second request it is there sooner.
  experimental: { inlineCss: true },
  turbopack: { root: __dirname },
  // The share image reads these while it is made.
  outputFileTracingIncludes: {
    "/opengraph-image": ["src/assets/*"],
    "/twitter-image": ["src/assets/*"],
  },
};

export default nextConfig;
