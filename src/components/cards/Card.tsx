import React from 'react';

interface CardProps {
  icon?: React.ReactNode;
  title?: React.ReactNode;
  right?: React.ReactNode;
  ariaLabel?: string;
  className?: string;
  children: React.ReactNode;
}

export const Card: React.FC<CardProps> = ({
  icon,
  title,
  right,
  ariaLabel,
  className = '',
  children,
}) => {
  return (
    <section
      aria-label={ariaLabel}
      className={`rounded-[16px] bg-island-card ring-1 ring-white/[0.04] p-3 flex flex-col gap-2 min-w-0 ${className}`}
    >
      {(icon || title || right) && (
        <header className="flex items-center justify-between gap-2 min-w-0">
          <div className="flex items-center gap-1.5 min-w-0">
            {icon && <span className="shrink-0 flex items-center">{icon}</span>}
            {title && (
              <h3 className="text-[12.5px] font-semibold text-zinc-100 leading-none truncate min-w-0">
                {title}
              </h3>
            )}
          </div>
          {right && <div className="shrink-0 flex items-center gap-1.5">{right}</div>}
        </header>
      )}
      {children}
    </section>
  );
};
