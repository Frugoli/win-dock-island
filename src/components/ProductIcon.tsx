import React from 'react';
import { Code2, Hexagon, Sparkle } from 'lucide-react';
import type { ProviderId } from '../types/telemetry';

interface ProductIconProps {
  product: ProviderId;
  color: string;
  /** Pixel size of the square icon. */
  size?: number;
  className?: string;
}

/** Product glyph tinted with the account's color (its shade tells two accounts apart). */
export const ProductIcon: React.FC<ProductIconProps> = ({ product, color, size = 14, className = '' }) => {
  const style = { width: size, height: size, color };
  const cls = `shrink-0 ${className}`;
  if (product === 'claude') return <Sparkle className={cls} style={{ ...style, fill: color }} aria-hidden="true" />;
  if (product === 'codex') return <Hexagon className={cls} style={style} strokeWidth={2.4} aria-hidden="true" />;
  return <Code2 className={cls} style={style} aria-hidden="true" />;
};
