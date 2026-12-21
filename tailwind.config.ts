import type { Config } from 'tailwindcss';

const config: Config = {
  content: ['./index.html', './src/**/*.{ts,tsx}'],
  theme: {
    extend: {
      fontFamily: {
        sans: ['"Segoe UI Variable"', '"SF Pro Display"', 'Inter', 'system-ui', 'sans-serif'],
        mono: ['"Cascadia Code"', '"JetBrains Mono"', 'ui-monospace', 'monospace'],
      },
      colors: {
        island: {
          bg: '#08080b',
          card: '#151517',
          surface: '#121218',
          surfaceHover: '#191922',
          border: 'rgba(255, 255, 255, 0.09)',
        },
        claude: {
          DEFAULT: '#d97757',
          soft: 'rgba(217, 119, 87, 0.16)',
        },
        antigravity: {
          DEFAULT: '#7c8cf8',
          accent: '#a78bfa',
          soft: 'rgba(124, 140, 248, 0.15)',
        },
      },
      boxShadow: {
        island: '0 16px 48px rgba(0, 0, 0, 0.72), 0 0 0 1px rgba(255, 255, 255, 0.08)',
        glowClaude: '0 0 18px rgba(217, 119, 87, 0.35)',
        glowAgy: '0 0 18px rgba(96, 165, 250, 0.35)',
      },
    },
  },
  plugins: [],
};

export default config;
