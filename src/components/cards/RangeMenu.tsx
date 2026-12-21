import React from 'react';
import { SpendRange } from '../../types/telemetry';
import { MenuSelect } from '../MenuSelect';

const OPTIONS: Array<{ value: SpendRange; label: string }> = [
  { value: 'today', label: 'Hoje' },
  { value: '7d', label: '7 dias' },
  { value: '30d', label: '30 dias' },
];

interface RangeMenuProps {
  value: SpendRange;
  onChange: (next: SpendRange) => void;
  onOpenChange?: (open: boolean) => void;
}

/** Spend period picker in the card header (in-shell dropdown, see MenuSelect). */
export const RangeMenu: React.FC<RangeMenuProps> = ({ value, onChange, onOpenChange }) => (
  <MenuSelect
    value={value}
    options={OPTIONS}
    onChange={onChange}
    onOpenChange={onOpenChange}
    ariaLabel="Período de gastos"
  />
);
