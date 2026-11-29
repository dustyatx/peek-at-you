stateDiagram-v2
  [*] --> Idle
  Idle --> Loading: open
  Loading --> Shown
  Shown --> [*]
