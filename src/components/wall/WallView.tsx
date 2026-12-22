import type { Brick, WallData } from '../../lib/types';
import { BrickWall, type WallRendererProps } from './BrickWall';

const renderers: Record<string, React.FC<WallRendererProps>> = {
  bricks: BrickWall,
};

interface WallViewProps {
  data: WallData;
  style?: string;
  onOpenBrick: (b: Brick) => void;
}

export function WallView({ data, style = 'bricks', onOpenBrick }: WallViewProps) {
  const Renderer = renderers[style] ?? BrickWall;
  return <Renderer data={data} onOpenBrick={onOpenBrick} />;
}
