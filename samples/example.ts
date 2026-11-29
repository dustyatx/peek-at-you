// Example TypeScript source for the code preview.
export interface Point {
  readonly x: number;
  readonly y: number;
}

type Shape = { kind: "circle"; r: number } | { kind: "rect"; w: number; h: number };

export function area(s: Shape): number {
  switch (s.kind) {
    case "circle":
      return Math.PI * s.r ** 2;
    case "rect":
      return s.w * s.h;
  }
}

export class Path<T extends Point = Point> {
  private points: T[] = [];
  add(p: T): this {
    this.points.push(p);
    return this;
  }
  get length(): number {
    return this.points.length;
  }
}

const shapes: Shape[] = [{ kind: "circle", r: 2 }, { kind: "rect", w: 3, h: 4 }];
console.log(`total area: ${shapes.map(area).reduce((a, b) => a + b, 0).toFixed(2)}`);
