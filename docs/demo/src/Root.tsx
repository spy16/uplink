import React from "react";
import { Composition } from "remotion";
import { Ad, LENGTH } from "./Ad";

export const Root: React.FC = () => (
  <Composition id="Ad" component={Ad} durationInFrames={LENGTH} fps={30} width={1920} height={1080} />
);
