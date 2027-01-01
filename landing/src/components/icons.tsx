import type { SVGProps } from "react";

type Props = SVGProps<SVGSVGElement>;

export function WindowsIcon(props: Props) {
  return (
    <svg viewBox="0 0 24 24" aria-hidden {...props}>
      <path
        fill="currentColor"
        d="M2 4.9 10.4 3.7v7.9H2zM11.5 3.6 22 2v9.6H11.5zM2 12.6h8.4v7.8L2 19.2zM11.5 12.6H22V22l-10.5-1.5z"
      />
    </svg>
  );
}

/** A penguin of our own, as plain as the window above. */
export function LinuxIcon(props: Props) {
  return (
    <svg viewBox="0 0 24 24" aria-hidden {...props}>
      <path
        fill="currentColor"
        fillRule="evenodd"
        d="M12 1.5c-2.7 0-4.300 2-4.300 4.700 0 2.500-.2 3.600-1.500 5.600C4.900 13.700 4 15.300 4 17.200c0 .5.1 1 .2 1.400l-1.500 1.700c-.4.5-.2 1.200.5 1.300l4.300.8c.7.1 1.300-.2 1.600-.7.9.2 1.900.3 2.900.3s2-.1 2.900-.3c.3.5.9.8 1.600.7l4.300-.8c.7-.1.9-.8.5-1.300l-1.500-1.700c.1-.4.2-.9.2-1.400 0-1.900-.9-3.500-2.200-5.400-1.300-2-1.500-3.100-1.500-5.600 0-2.700-1.600-4.700-4.300-4.700Zm-1.700 3.700c.6 0 1 .5 1 1.200s-.4 1.200-1 1.200-1-.5-1-1.200.4-1.200 1-1.200Zm3.400 0c.6 0 1 .5 1 1.200s-.4 1.200-1 1.200-1-.5-1-1.200.4-1.200 1-1.200ZM12 8.300l2.200 1.200L12 11.100 9.800 9.500 12 8.300Zm0 3.900c2.400 0 4.300 2.400 4.300 5.100 0 1.400-1.900 2.400-4.300 2.400s-4.300-1-4.300-2.400c0-2.700 1.900-5.100 4.300-5.100Z"
      />
    </svg>
  );
}

export function CheckIcon(props: Props) {
  return (
    <svg viewBox="0 0 24 24" aria-hidden {...props}>
      <path fill="none" stroke="currentColor" strokeWidth="3" strokeLinecap="square" d="m4.500 12.500 5 5 10-11" />
    </svg>
  );
}

export function OsIcon({ os, ...props }: { os: string } & Props) {
  return os === "Windows" ? <WindowsIcon {...props} /> : <LinuxIcon {...props} />;
}
